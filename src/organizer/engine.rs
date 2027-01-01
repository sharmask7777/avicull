//! # Reusable Organize Pipeline Engine
//!
//! Orchestrates the multi-stage photo organization pipeline:
//! 1. Mode and backend validation (local APFS vs cloud/network shares).
//! 2. Manifest initialization and SQLite child manifest discovery.
//! 3. Input tree scanning and metadata reconciliation.
//! 4. EXIF GPS resolution, gazetteer matching, and regional checklist prior assignment.
//! 5. Partitioning into cached vs new/reclassified bundles.
//! 6. Batched neural detection and species classification with cloud cache eviction.
//! 7. Temporal burst consensus pooling and user manual override preservation.
//! 8. POSIX hard link materialization, in-place non-destructive cataloging, or in-place renaming.
//! 9. Standalone HTML photo catalog generation.

use crate::burst::{smooth_burst_consensus, ClassifiedBundleItem};
use crate::catalog::{generate_html_catalog, CatalogItem, DEFAULT_CATALOG_FILENAME};
use crate::classifier::{MockSpeciesClassifier, OrtSpeciesClassifier, SpeciesClassifier};
use crate::db::{ExistingBundleMap, ManifestDb};
use crate::detector::{select_and_pad_bird_crop, BirdDetector, MockBirdDetector, OrtBirdDetector};
use crate::geo::resolve_locations;
use crate::location::gazetteer::GazetteerEngine;
use crate::location::path_parser::extract_candidate_location_tokens;
use crate::location::resolver::resolve_trip_locations;
use crate::organizer::{
    execute_inplace_bundle_rename_with_category, infer_prediction_from_stem,
    materialize_bundle_hardlinks, resolve_category_for_decision,
};
use crate::scanner::{
    extract_embedded_jpeg_preview, scan_input_tree_with_skip, validate_volume_and_disjointness,
};
use crate::types::{
    check_cancelled, emit_progress, AssetBundle, AssetCategory, CancelToken, ConfidenceMode,
    GpsCoordinate, LocationSource, OrganizationMode, ProgressSink, RoutingTier, DEFAULT_OUTPUT_DIR,
};
use crate::types::{OrganizeConfig, ReclassifyMode};
use anyhow::{anyhow, bail, Context, Result};
use image::DynamicImage;
use std::fs::File;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Decodes an image file for neural inference, prioritizing companion JPEGs and embedded RAW previews.
///
/// # Arguments
/// * `primary` - Path to the primary asset (e.g. RAW or JPEG).
/// * `companions` - Companion image paths (e.g. camera-generated JPEGs).
///
/// # Returns
/// Decoded dynamic image ready for cropping or embedding extraction.
///
/// # Errors
/// Returns error if the file cannot be read or decoded into an image.
fn load_image_for_inference(primary: &Path, companions: &[PathBuf]) -> Result<DynamicImage> {
    // Priority 1: Check companion images for JPEG for ultra-fast decoding
    for comp in companions {
        let ext = comp
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_lowercase();
        if ext == "jpg" || ext == "jpeg" {
            if let Ok(img) = image::open(comp) {
                return Ok(img);
            }
        }
    }

    // Priority 2: If primary is JPEG or common raster format, decode directly
    let prim_ext = primary
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase();
    if prim_ext == "jpg"
        || prim_ext == "jpeg"
        || prim_ext == "png"
        || prim_ext == "tif"
        || prim_ext == "tiff"
    {
        if let Ok(img) = image::open(primary) {
            return Ok(img);
        }
    }

    // Priority 3: RAW file — scan for largest embedded JPEG preview
    if let Ok(mut f) = File::open(primary) {
        let mut buffer = Vec::new();
        let _ = f.read_to_end(&mut buffer);
        if let Some(jpeg_bytes) = extract_embedded_jpeg_preview(&buffer) {
            if let Ok(img) = image::load_from_memory(&jpeg_bytes) {
                return Ok(img);
            }
        }
    }

    // Fallback: Attempt standard image::open
    image::open(primary).with_context(|| format!("Failed to decode image {}", primary.display()))
}

/// Prepares an image path for the batch inference subprocess.
///
/// For RAW files lacking a companion JPEG, extracts an embedded preview into a temporary directory.
fn prepare_image_for_inference(bundle: &AssetBundle, temp_dir: &Path, idx: usize) -> PathBuf {
    for comp in &bundle.companion_images {
        let ext = comp
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_lowercase();
        if ext == "jpg" || ext == "jpeg" {
            return comp.clone();
        }
    }

    let prim_ext = bundle
        .primary_image
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase();
    if prim_ext == "jpg" || prim_ext == "jpeg" || prim_ext == "png" {
        return bundle.primary_image.clone();
    }

    // Try extracting embedded preview for RAW
    if let Ok(mut f) = File::open(&bundle.primary_image) {
        let mut buffer = Vec::new();
        if f.read_to_end(&mut buffer).is_ok() {
            if let Some(preview_bytes) = extract_embedded_jpeg_preview(&buffer) {
                let out_path = temp_dir.join(format!("preview_{idx}.jpg"));
                if std::fs::write(&out_path, preview_bytes).is_ok() {
                    return out_path;
                }
            }
        }
    }

    bundle.primary_image.clone()
}

#[derive(serde::Serialize)]
struct BatchTask {
    bundle_id: String,
    primary_image: PathBuf,
    trip_folder_name: String,
    latitude: Option<f64>,
    longitude: Option<f64>,
    region_code: String,
}

#[derive(serde::Deserialize)]
struct InferResultItem {
    bundle_id: String,
    detection_confidence: f32,
    top_predictions: Vec<crate::types::SpeciesPrediction>,
    embedding: Vec<f32>,
    #[serde(default)]
    #[allow(dead_code)]
    category: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    assigned_species_slug: Option<String>,
}

/// Constructs the `uv run` command for Python batch inference with strict offline invariants.
///
/// Configures environment variables `HF_HUB_OFFLINE=1`, `TRANSFORMERS_OFFLINE=1`,
/// `HF_HUB_VERBOSITY=error`, `TRANSFORMERS_VERBOSITY=error`, and `HF_HUB_DISABLE_SYMLINKS_WARNING=1`
/// to guarantee zero outbound network requests and eliminate unauthenticated Hugging Face Hub
/// rate-limit warnings during classification.
///
/// # Arguments
/// * `infer_script` - File path to the Python inference script (`infer.py`).
/// * `models_dir` - Directory containing species embeddings and detector weights.
/// * `batch_file` - Path to the batch task input JSON file.
/// * `output_file` - Path where batch results JSON will be written.
/// * `min_detect` - Detection confidence threshold for subject localization.
/// * `geo_prior_weight` - Exponent $\alpha$ weighting geographic prior vs. visual logits.
///
/// # Returns
/// A configured [`std::process::Command`] ready to be spawned.
#[must_use]
pub fn build_inference_command(
    infer_script: &Path,
    models_dir: &Path,
    batch_file: &Path,
    output_file: &Path,
    min_detect: f32,
    geo_prior_weight: f32,
    region_cache_dir: Option<&Path>,
) -> std::process::Command {
    let mut cmd = std::process::Command::new("uv");
    cmd.args([
        "run",
        "--with",
        "torch,open-clip-torch,safetensors,ultralytics,pillow",
        "python3",
        infer_script.to_str().unwrap_or("scripts/infer.py"),
        "--models-dir",
        models_dir.to_str().unwrap_or("models"),
        "--batch-file",
        batch_file.to_str().unwrap_or(""),
        "--output-file",
        output_file.to_str().unwrap_or(""),
        "--min-detect",
        &min_detect.to_string(),
        "--geo-prior-weight",
        &geo_prior_weight.to_string(),
    ]);
    cmd.envs([
        ("HF_HUB_OFFLINE", "1"),
        ("HF_HUB_VERBOSITY", "error"),
        ("TRANSFORMERS_OFFLINE", "1"),
        ("TRANSFORMERS_VERBOSITY", "error"),
        ("HF_HUB_DISABLE_SYMLINKS_WARNING", "1"),
    ]);
    if let Some(dir) = region_cache_dir {
        cmd.env("AVICULL_REGION_CACHE_DIR", dir);
    }
    cmd
}

/// Builds a [`std::process::Command`] to download and initialize the eBird taxonomy,
/// BioCLIP embeddings, and YOLO detector weights into `models_dir`.
///
/// # Arguments
/// * `script_path` - Resolved path to `build_taxonomy_embeddings.py`.
/// * `models_dir` - Target models cache directory where artifacts are written.
///
/// # Returns
/// A configured [`std::process::Command`] ready to be executed.
#[must_use]
pub fn build_taxonomy_embeddings_command(
    script_path: &Path,
    models_dir: &Path,
) -> std::process::Command {
    let mut cmd = std::process::Command::new("uv");
    cmd.args([
        "run",
        "--with",
        "torch,open-clip-torch,safetensors,ultralytics",
        "python3",
    ])
    .arg(script_path)
    .arg(models_dir);
    cmd
}

/// Executes batch neural detection and species classification via Python subprocess runner.
fn run_batch_inference(
    bundles: &[&AssetBundle],
    models_dir: &Path,
    min_detect: f32,
    geo_prior_weight: f32,
    bundle_regions: &std::collections::HashMap<String, String>,
    region_cache_dir: Option<&Path>,
) -> Result<std::collections::HashMap<String, ClassifiedBundleItem>> {
    let infer_script = crate::classifier::resolve_inference_script()?;
    let embeddings_file = models_dir.join("species_embeddings.safetensors");

    if !infer_script.exists() || !embeddings_file.exists() {
        return Err(anyhow!("Real models or infer.py script not found"));
    }

    let temp_dir = tempfile::tempdir()?;
    let batch_file = temp_dir.path().join("batch_tasks.json");
    let output_file = temp_dir.path().join("batch_results.json");

    let mut tasks = Vec::with_capacity(bundles.len());

    for (idx, bundle) in bundles.iter().enumerate() {
        let img_path = prepare_image_for_inference(bundle, temp_dir.path(), idx);
        let (lat, lon) = match bundle.gps_coords {
            Some(coords) => (Some(coords.latitude), Some(coords.longitude)),
            None => (None, None),
        };
        let region = bundle_regions
            .get(&bundle.bundle_id)
            .cloned()
            .unwrap_or_default();

        tasks.push(BatchTask {
            bundle_id: bundle.bundle_id.clone(),
            primary_image: img_path,
            trip_folder_name: bundle.trip_folder_name.clone(),
            latitude: lat,
            longitude: lon,
            region_code: region,
        });
    }

    std::fs::write(&batch_file, serde_json::to_string(&tasks)?)?;

    let mut child = build_inference_command(
        &infer_script,
        models_dir,
        &batch_file,
        &output_file,
        min_detect,
        geo_prior_weight,
        region_cache_dir,
    )
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::piped())
    .spawn()?;

    let mut err_lines = Vec::new();
    if let Some(stderr) = child.stderr.take() {
        use std::io::BufRead;
        let reader = std::io::BufReader::new(stderr);
        for line in reader.lines().map_while(std::result::Result::ok) {
            eprintln!("{line}");
            err_lines.push(line);
        }
    }

    let status = child.wait()?;
    if !status.success() {
        let err_msg = err_lines.join("\n");
        return Err(anyhow!("Python inference runner failed: {err_msg}"));
    }

    let results_data = std::fs::read(&output_file)?;
    let parsed: Vec<InferResultItem> = serde_json::from_slice(&results_data)?;

    let mut map = std::collections::HashMap::new();
    let bundle_map: std::collections::HashMap<_, _> =
        bundles.iter().map(|b| (&b.bundle_id, *b)).collect();

    for item in parsed {
        if let Some(bundle) = bundle_map.get(&item.bundle_id) {
            let top_predictions = item.top_predictions;
            let detection_confidence = item.detection_confidence;

            let posteriors: Vec<(String, f32)> = top_predictions
                .iter()
                .map(|p| (p.taxon_id.clone(), p.combined_score))
                .collect();

            map.insert(
                item.bundle_id.clone(),
                ClassifiedBundleItem {
                    bundle_id: item.bundle_id,
                    trip_folder: bundle.trip_folder_name.clone(),
                    capture_timestamp_ms: bundle.capture_timestamp_ms,
                    detection_confidence,
                    bbox_norm: None,
                    embedding: item.embedding,
                    top_predictions,
                    posteriors,
                },
            );
        }
    }

    Ok(map)
}

/// Fallback in-process parallel classification using Rayon.
fn run_fallback_parallel_classification(
    new_bundles: &[&AssetBundle],
    detector: &std::sync::Arc<Box<dyn BirdDetector>>,
    classifier: &std::sync::Arc<Box<dyn SpeciesClassifier>>,
    min_detect: f32,
    geo_prior_weight: f32,
    bundle_regions: &std::collections::HashMap<String, String>,
) -> std::collections::HashMap<String, ClassifiedBundleItem> {
    use rayon::prelude::*;
    let total = new_bundles.len();
    let completed = std::sync::atomic::AtomicUsize::new(0);
    let interval = if total <= 20 {
        5
    } else if total <= 100 {
        10
    } else {
        25
    };

    new_bundles
        .par_iter()
        .map(|bundle| {
            let img_res = load_image_for_inference(&bundle.primary_image, &bundle.companion_images);
            let (crop_res, det_conf, bbox) = match img_res {
                Ok(img) => {
                    let detections = detector.detect(&img).unwrap_or_default();
                    match select_and_pad_bird_crop(&img, &detections, min_detect, (224, 224)) {
                        Some((cropped, b, conf)) => (Some(cropped), conf, Some(b)),
                        None => (None, 0.0, None),
                    }
                }
                Err(_) => (None, 0.0, None),
            };

            let item = if let Some(cropped) = crop_res {
                let region = bundle_regions
                    .get(&bundle.bundle_id)
                    .map(std::string::String::as_str);
                let (emb, preds) = classifier
                    .classify_with_region(&cropped, bundle.gps_coords, region, geo_prior_weight)
                    .unwrap_or_else(|_| (Vec::new(), vec![]));

                if preds.is_empty() {
                    if let Some((_cat, pred, _tier)) =
                        infer_prediction_from_stem(&bundle.original_stem)
                    {
                        let posteriors = vec![(pred.taxon_id.clone(), pred.combined_score)];
                        ClassifiedBundleItem {
                            bundle_id: bundle.bundle_id.clone(),
                            trip_folder: bundle.trip_folder_name.clone(),
                            capture_timestamp_ms: bundle.capture_timestamp_ms,
                            detection_confidence: 0.90,
                            bbox_norm: bbox,
                            embedding: emb,
                            top_predictions: vec![pred],
                            posteriors,
                        }
                    } else {
                        ClassifiedBundleItem {
                            bundle_id: bundle.bundle_id.clone(),
                            trip_folder: bundle.trip_folder_name.clone(),
                            capture_timestamp_ms: bundle.capture_timestamp_ms,
                            detection_confidence: det_conf,
                            bbox_norm: bbox,
                            embedding: emb,
                            top_predictions: preds,
                            posteriors: vec![],
                        }
                    }
                } else {
                    let posteriors: Vec<(String, f32)> = preds
                        .iter()
                        .map(|p| (p.taxon_id.clone(), p.combined_score))
                        .collect();

                    ClassifiedBundleItem {
                        bundle_id: bundle.bundle_id.clone(),
                        trip_folder: bundle.trip_folder_name.clone(),
                        capture_timestamp_ms: bundle.capture_timestamp_ms,
                        detection_confidence: det_conf,
                        bbox_norm: bbox,
                        embedding: emb,
                        top_predictions: preds,
                        posteriors,
                    }
                }
            } else if let Some((_cat, pred, _tier)) =
                infer_prediction_from_stem(&bundle.original_stem)
            {
                let posteriors = vec![(pred.taxon_id.clone(), pred.combined_score)];
                let mut fallback_emb = vec![0.0f32; 512];
                fallback_emb[0] = 1.0;
                ClassifiedBundleItem {
                    bundle_id: bundle.bundle_id.clone(),
                    trip_folder: bundle.trip_folder_name.clone(),
                    capture_timestamp_ms: bundle.capture_timestamp_ms,
                    detection_confidence: 0.90,
                    bbox_norm: None,
                    embedding: fallback_emb,
                    top_predictions: vec![pred],
                    posteriors,
                }
            } else {
                ClassifiedBundleItem {
                    bundle_id: bundle.bundle_id.clone(),
                    trip_folder: bundle.trip_folder_name.clone(),
                    capture_timestamp_ms: bundle.capture_timestamp_ms,
                    detection_confidence: 0.0,
                    bbox_norm: None,
                    embedding: Vec::new(),
                    top_predictions: vec![],
                    posteriors: vec![],
                }
            };

            let count = completed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if count.is_multiple_of(interval) || count == total {
                let pct = (count * 100).checked_div(total).unwrap_or(100);
                eprintln!(
                    "[classification] Fallback progress: {count}/{total} ({pct}%) bundles processed..."
                );
            }

            (bundle.bundle_id.clone(), item)
        })
        .collect()
}

/// Returns `true` when the recorded directory signature and run mode match the current directory.
///
/// Used to short-circuit organize runs that would find nothing new.
fn directory_signature_matches(db: &crate::db::ManifestDb, args: &OrganizeConfig) -> bool {
    let Ok(Some(saved_sig)) = db.get_directory_sync_state(".") else {
        return false;
    };
    let Ok(current_sig) = crate::scanner::probe::compute_directory_signature(&args.input) else {
        return false;
    };
    let mode_matches = db
        .get_latest_run_mode()
        .unwrap_or(None)
        .is_none_or(|m| m == args.mode);
    current_sig == saved_sig && mode_matches
}

/// Resolves the region code for `bundle` for region-cache purposes only.
///
/// Prefers the location resolution, then the persisted bundle/directory locations, then the
/// gazetteer match within 300 km of the bundle's own GPS. Never written back: the bio priors keep
/// their existing provenance rules.
fn regions_for_bundle(
    bundle: &AssetBundle,
    bundle_regions: &std::collections::HashMap<String, String>,
    gazetteer: &GazetteerEngine,
    db: &crate::db::ManifestDb,
) -> Option<String> {
    if let Some(region) = bundle_regions
        .get(&bundle.bundle_id)
        .filter(|r| !r.is_empty())
    {
        return Some(region.clone());
    }
    let relative = bundle
        .relative_path
        .as_deref()
        .unwrap_or(&bundle.primary_image);
    let persisted = db
        .get_bundle_location(&bundle.bundle_id)
        .ok()
        .flatten()
        .or_else(|| {
            db.get_hierarchical_directory_location(relative)
                .ok()
                .flatten()
        })
        .or_else(|| {
            db.get_directory_location(&bundle.trip_folder_name)
                .ok()
                .flatten()
        });
    if let Some(region) = persisted
        .map(|loc| loc.region_code)
        .filter(|r| !r.is_empty())
    {
        return Some(region);
    }
    let coords = bundle.gps_coords?;
    gazetteer
        .find_nearest(coords.latitude, coords.longitude, Some(300.0))
        .map(|(entry, _dist)| entry.region_code.clone())
        .filter(|r| !r.is_empty())
}

/// Region lookup keyed by bundle id, including bundles that are not being reclassified.
pub type TripRegionMap = std::collections::HashMap<String, String>;

pub use super::region_sync::RegionCollection;

/// Chooses the region codes to refresh and refreshes their checklists.
///
/// Prints the eBird hint once when no API key is set and returns `models_dir/region_cache` for
/// `infer.py`. Selection and budgeting live in [`RegionCollection::plan`]. Prints one
/// summary line per run (`fetched/skipped-fresh/failed/over-cap`) so the 15-region cap
/// truncation is never silent.
fn refresh_region_checklists(
    args: &OrganizeConfig,
    models_dir: Option<&Path>,
    selected: &[&AssetBundle],
    regions_for: &TripRegionMap,
) -> Option<PathBuf> {
    let models_dir = models_dir?;
    let collection = RegionCollection::collect(selected, regions_for);
    if collection.representatives.is_empty() {
        println!(
            "[avicull] {}",
            crate::classifier::RegionRefreshSummary::default().line()
        );
        return Some(crate::classifier::region_cache_dir(models_dir));
    }

    if std::env::var("EBIRD_API_KEY").is_err() {
        println!(
            "[avicull] Note: set EBIRD_API_KEY to fetch live eBird regional bird lists; using bundled checklist for birds."
        );
    }

    let planned = collection.plan(models_dir, args);
    let mut summary = crate::classifier::RegionRefreshSummary {
        over_cap: collection
            .representatives
            .len()
            .saturating_sub(planned.len()),
        ..crate::classifier::RegionRefreshSummary::default()
    };
    for region in &planned {
        if let Some((lat, lng)) = collection.representatives.get(region) {
            let (_, outcome) = crate::classifier::ensure_region_checklist_outcome(
                region,
                *lat,
                *lng,
                models_dir,
                args.update_region_cache,
                crate::classifier::REGION_CACHE_TTL_SECS,
                None,
            );
            summary.record(outcome);
        }
    }
    println!("[avicull] {}", summary.line());

    Some(crate::classifier::region_cache_dir(models_dir))
}

/// Resolves the models directory from user flag, local workspace, or global cache, prompting if interactive.
fn resolve_or_prompt_models_dir(
    requested: Option<PathBuf>,
    no_prompt: bool,
) -> Result<Option<PathBuf>> {
    resolve_models_dir_internal(requested, no_prompt, true)
}

/// Read-only model-directory resolution for previews and dry runs: never prompts and
/// never creates directories or extracts regional checklists.
fn resolve_models_dir_readonly(
    requested: Option<PathBuf>,
    no_prompt: bool,
) -> Result<Option<PathBuf>> {
    resolve_models_dir_internal(requested, no_prompt, false)
}

fn resolve_models_dir_internal(
    requested: Option<PathBuf>,
    no_prompt: bool,
    sync_checklists: bool,
) -> Result<Option<PathBuf>> {
    let allow_prompt = !no_prompt && sync_checklists;
    let resolved = if let Some(r) = requested {
        Some(r)
    } else {
        // Check local ./models directory
        let local_models = PathBuf::from("models");
        if local_models.join("species_embeddings.safetensors").exists() {
            Some(local_models)
        } else {
            // Check persistent user cache ~/.cache/avicull/models
            let home = std::env::var("HOME").ok();
            let cache_dir = home.map(|h| PathBuf::from(h).join(".cache/avicull/models"));
            if let Some(ref c_dir) = cache_dir {
                if c_dir.join("species_embeddings.safetensors").exists() {
                    let manifest_path = c_dir.join("manifest.json");
                    if let Ok(meta) = std::fs::metadata(&manifest_path) {
                        if let Ok(modified) = meta.modified() {
                            if let Ok(elapsed) = modified.elapsed() {
                                if elapsed.as_secs() > 30 * 86400 {
                                    println!(
                                        "[avicull] Note: Model cache is over 30 days old. You can update the eBird taxonomy anytime."
                                    );
                                }
                            }
                        }
                    }
                    Some(c_dir.clone())
                } else if allow_prompt && std::io::stdin().is_terminal() {
                    // Prompt user in interactive terminal sessions
                    use std::io::{self, Write};
                    print!(
                        "\n[avicull] Avian neural weights and 11,000-species eBird taxonomy (~30 MB) not found in cache.\nWould you like to download & initialize them into '{}' now? [Y/n]: ",
                        c_dir.display()
                    );
                    let _ = io::stdout().flush();

                    let mut input = String::new();
                    if io::stdin().read_line(&mut input).is_ok() {
                        let choice = input.trim().to_lowercase();
                        if choice.is_empty() || choice == "y" || choice == "yes" {
                            println!(
                                "[avicull] Initializing eBird taxonomy & BioCLIP embeddings on Apple Silicon GPU..."
                            );
                            std::fs::create_dir_all(c_dir)?;
                            let status_res = crate::classifier::resolve_build_taxonomy_script()
                                .and_then(|script| {
                                    build_taxonomy_embeddings_command(&script, c_dir)
                                        .status()
                                        .map_err(anyhow::Error::from)
                                });

                            match status_res {
                                Ok(status) if status.success() => {
                                    println!(
                                        "[avicull] ✓ Models successfully installed to '{}' and ready for reuse across all future runs.",
                                        c_dir.display()
                                    );
                                    Some(c_dir.clone())
                                }
                                _ => {
                                    eprintln!(
                                        "[avicull] Warning: Failed to download models. Falling back to mock classifier."
                                    );
                                    None
                                }
                            }
                        } else {
                            println!(
                                "[avicull] Skipping model download. Falling back to mock classifier."
                            );
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        }
    };

    if sync_checklists {
        if let Some(ref m_dir) = resolved {
            crate::classifier::sync_regional_checklists(m_dir)?;
        }
    }

    Ok(resolved)
}

/// Resolves `(operating_root, db_path, skip_dir)` for an organize/reclassify invocation.
fn resolve_organize_target_paths(
    args: &OrganizeConfig,
    db_path_override: Option<&Path>,
) -> Result<(PathBuf, PathBuf, Option<PathBuf>)> {
    let is_inplace = matches!(
        args.mode,
        OrganizationMode::InPlace | OrganizationMode::InPlaceRename
    );

    if let Some(explicit_db) = db_path_override {
        let operating_root = if is_inplace {
            crate::catalog::resolve_operating_root(explicit_db)
        } else {
            let output_dir = args
                .output
                .clone()
                .unwrap_or_else(|| crate::catalog::resolve_operating_root(explicit_db));
            validate_volume_and_disjointness(&args.input, &output_dir)?;
            output_dir
        };
        let skip_dir = if is_inplace {
            None
        } else {
            Some(operating_root.clone())
        };
        return Ok((operating_root, explicit_db.to_path_buf(), skip_dir));
    }

    if is_inplace {
        if args.output.is_some() {
            println!(
                "[avicull] Note: In in-place mode, photos and manifests are organized directly in '--input'; '--output' is ignored."
            );
        }
        let unhidden_db = args
            .input
            .join(crate::catalog::CATALOG_FILES_DIR)
            .join("manifest.sqlite");
        let legacy_db = args
            .input
            .join(crate::catalog::LEGACY_CATALOG_FILES_DIR)
            .join("manifest.sqlite");
        let db_p = if legacy_db.exists() && !unhidden_db.exists() {
            legacy_db
        } else {
            unhidden_db
        };
        Ok((args.input.clone(), db_p, None))
    } else {
        let output_dir = args
            .output
            .clone()
            .unwrap_or_else(|| args.input.join(DEFAULT_OUTPUT_DIR));
        validate_volume_and_disjointness(&args.input, &output_dir)?;
        let unhidden_db = output_dir
            .join(crate::catalog::CATALOG_FILES_DIR)
            .join("manifest.sqlite");
        let legacy_db = output_dir
            .join(crate::catalog::LEGACY_CATALOG_FILES_DIR)
            .join("manifest.sqlite");
        let db_p = if legacy_db.exists() && !unhidden_db.exists() {
            legacy_db
        } else {
            unhidden_db
        };
        Ok((output_dir.clone(), db_p, Some(output_dir)))
    }
}

/// Executes the full organize pipeline for a single target directory.
///
/// # Arguments
/// * `args` - Configuration parameters defining input paths, organization mode, confidence thresholds, and threads.
///
/// # Returns
/// `Ok(())` upon successful completion of scanning, classification, linking/renaming, and catalog generation.
///
/// # Errors
/// Returns error if volume disjointness checks fail, filesystem I/O fails, or SQLite operations fail.
pub fn run_organize<'a>(args: impl Into<std::borrow::Cow<'a, OrganizeConfig>>) -> Result<()> {
    run_organize_with_options(args, None, None, None)
}

/// Runs the core `organize` / `reclassify` pipeline with optional explicit manifest DB override,
/// progress callback sink, and cooperative cancellation token.
///
/// # Arguments
/// * `args` - Configuration parameters defining input paths, organization mode, confidence thresholds, and threads.
/// * `db_path_override` - Optional explicit `manifest.sqlite` path (used by `reclassify --db`).
/// * `progress` - Optional progress event callback sink.
/// * `cancel` - Optional cooperative cancellation token checked before pipeline stages.
///
/// # Returns
/// `Ok(())` upon successful completion of scanning, classification, linking/renaming, and catalog generation.
///
/// # Errors
/// Returns error if cancelled, volume disjointness checks fail, filesystem I/O fails, or SQLite operations fail.
// Architectural justification: run_organize_with_options is the top-level execution coordinator
// bridging filesystem scanning, model inference, APFS hard-linking, SQLite journaling, and HTML catalog emission.
#[allow(clippy::cognitive_complexity)]
pub fn run_organize_with_options<'a>(
    args: impl Into<std::borrow::Cow<'a, OrganizeConfig>>,
    db_path_override: Option<&Path>,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Organize")?;

    let args = args.into();
    let args = args.as_ref();
    emit_progress(
        progress,
        "organize",
        0,
        None,
        "Starting organize pipeline",
        false,
    );
    check_cancelled(cancel, "Organize")?;
    println!("== avicull organize ==");
    if let Some(t) = args.threads {
        rayon::ThreadPoolBuilder::new()
            .num_threads(t)
            .build_global()
            .ok();
    }

    let storage_backend = crate::storage::detect_storage_backend(&args.input);
    crate::organizer::validate_organization_mode_for_backend(storage_backend.as_ref(), args.mode)?;

    let (operating_root, db_path, skip_dir) =
        resolve_organize_target_paths(args, db_path_override)?;

    let db = ManifestDb::open_or_create(&db_path)?;

    if args.view_only {
        check_cancelled(cancel, "Catalog generation")?;
        emit_progress(
            progress,
            "catalog",
            0,
            Some(1),
            "Regenerating catalog in view-only mode",
            false,
        );
        check_cancelled(cancel, "Catalog generation")?;
        let cat_path = crate::organizer::regenerate_catalog_from_manifest(
            &db,
            &operating_root,
            None,
            Some(args.mode),
        )?;
        emit_progress(
            progress,
            "catalog",
            1,
            Some(1),
            "Regenerated catalog in view-only mode",
            false,
        );
        check_cancelled(cancel, "Catalog generation")?;
        emit_progress(
            progress,
            "organize",
            1,
            None,
            "View-only organize complete",
            false,
        );
        check_cancelled(cancel, "Organize")?;
        println!(
            "✓ View-only update complete. Regenerated catalog at '{}'",
            cat_path.display()
        );
        return Ok(());
    }

    if args.reclassify && args.reclassify_mode == ReclassifyMode::Fast {
        reclassify_from_cached_embeddings_with_control(
            &db,
            &operating_root,
            args,
            progress,
            cancel,
        )?;
        emit_progress(
            progress,
            "organize",
            1,
            None,
            "Fast reclassify complete",
            false,
        );
        check_cancelled(cancel, "Organize")?;
        return Ok(());
    }

    // `--update-region-cache` deliberately falls through so the refresh below runs for every
    // bundle; the manifest, catalog and directory signature are still rewritten by normal flow.
    let catalog_path = operating_root.join(DEFAULT_CATALOG_FILENAME);
    if !args.force
        && !args.reclassify
        && !args.update_region_cache
        && catalog_path.exists()
        && directory_signature_matches(&db, args)
    {
        println!(
            "⚡ Directory '{}' is already up to date (unchanged signature). Skipping.",
            args.input.display()
        );
        return Ok(());
    }

    // Discover and import child manifests from subdirectories if any exist
    if let Ok(child_manifests) = crate::scanner::discover_child_manifests(&args.input) {
        for (child_path, child_rel_dir) in child_manifests {
            if let Ok(imported_count) = db.import_child_manifest(&child_path, &child_rel_dir) {
                if imported_count > 0 {
                    println!(
                        "Inheritance: Imported {} bundle(s) from child subdirectory manifest '{}'.",
                        imported_count,
                        child_rel_dir.display()
                    );
                }
            }
        }
    }

    let mut existing_bundle_map = if args.force {
        ExistingBundleMap::new()
    } else {
        db.get_existing_bundle_map().unwrap_or_default()
    };

    let mut _reconciled_moves_count = 0;
    if args.mode == OrganizationMode::InPlaceRename
        && operating_root.exists()
        && !existing_bundle_map.is_empty()
    {
        match crate::organizer::reconcile_inplace_manual_renames(
            &operating_root,
            &db,
            &mut existing_bundle_map,
        ) {
            Ok(count) => {
                _reconciled_moves_count = count;
                if count > 0 {
                    println!(
                        "Reconciliation: Reconciled {count} manual in-place rename(s) into durable SQLite overrides."
                    );
                }
            }
            Err(e) => {
                eprintln!("Warning: Failed to reconcile manual in-place renames: {e}");
            }
        }
    }

    check_cancelled(cancel, "Scan")?;
    emit_progress(
        progress,
        "scan",
        0,
        None,
        "Scanning source directory",
        false,
    );
    check_cancelled(cancel, "Scan")?;
    println!("Scanning source directory '{}'...", args.input.display());
    let mut all_discovered = scan_input_tree_with_skip(&args.input, skip_dir.as_deref())?;
    emit_progress(
        progress,
        "scan",
        all_discovered.len(),
        Some(all_discovered.len()),
        "Scanned source directory",
        false,
    );
    check_cancelled(cancel, "Scan")?;
    for bundle in &mut all_discovered {
        if let Some((_, old_bundle)) = existing_bundle_map.get_by_bundle(bundle) {
            bundle.bundle_id.clone_from(&old_bundle.bundle_id);
            bundle.original_stem = old_bundle.original_stem.clone();
            if bundle.gps_coords.is_none() {
                bundle.gps_coords = old_bundle.gps_coords;
            }
            if bundle.capture_timestamp_ms.is_none() {
                bundle.capture_timestamp_ms = old_bundle.capture_timestamp_ms;
            }
            if bundle.resolved_location_name.is_none() {
                bundle.resolved_location_name = old_bundle.resolved_location_name.clone();
            }
        }
    }
    println!(
        "Discovered {} total photo bundles in source.",
        all_discovered.len()
    );

    // Prune missing/deleted bundles from manifest so catalog and state accurately reflect surviving files
    if !existing_bundle_map.is_empty() {
        match crate::organizer::prune_missing_bundles_from_manifest(
            &all_discovered,
            &db,
            &mut existing_bundle_map,
        ) {
            Ok(pruned) if pruned > 0 => {
                println!("Reconciliation: Pruned {pruned} deleted bundle(s) from SQLite manifest.");
            }
            Err(e) => {
                eprintln!("Warning: Failed to prune missing bundles from manifest: {e}");
            }
            _ => {}
        }
    }

    println!(
        "Resolving EXIF metadata and GPS coordinates across {} bundles...",
        all_discovered.len()
    );
    let def_coords = match (args.default_lat, args.default_lon) {
        (Some(la), Some(lo)) => Some((la, lo)),
        _ => None,
    };
    resolve_locations(
        &mut all_discovered,
        args.locations_file.as_deref(),
        def_coords,
    )?;
    let with_gps_count = all_discovered
        .iter()
        .filter(|b| b.gps_coords.is_some())
        .count();
    if args.verbose || with_gps_count > 0 {
        println!(
            "✓ Resolved GPS coordinates for {}/{} bundles.",
            with_gps_count,
            all_discovered.len()
        );
    }

    // Location resolution via Gazetteer and Path Inference for bundles lacking EXIF GPS
    let mut bundle_regions: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let gazetteer_engine = GazetteerEngine::load_embedded()?;

    // Group trips where bundles lack EXIF GPS, or all trips if global --location is specified
    let mut trip_map: std::collections::BTreeMap<String, Vec<&AssetBundle>> =
        std::collections::BTreeMap::new();
    for bundle in &all_discovered {
        let lacks_exif = bundle
            .gps_coords
            .is_none_or(|c| c.source != LocationSource::ExifGps);
        if lacks_exif || args.location.is_some() {
            trip_map
                .entry(bundle.trip_folder_name.clone())
                .or_default()
                .push(bundle);
        }
    }

    if !trip_map.is_empty() || args.location.is_some() {
        let mut trips_to_tokens = Vec::new();
        for (trip_name, b_list) in &trip_map {
            let mut tokens = Vec::new();
            for b in b_list {
                for t in extract_candidate_location_tokens(&b.primary_image) {
                    if !tokens.contains(&t) {
                        tokens.push(t);
                    }
                }
            }
            for t in extract_candidate_location_tokens(Path::new(trip_name)) {
                if !tokens.contains(&t) {
                    tokens.push(t);
                }
            }
            trips_to_tokens.push((trip_name.clone(), tokens));
        }

        let mut stdin = std::io::stdin().lock();
        let mut stdout = std::io::stdout();
        let is_interactive = !args.no_prompt && std::io::stdin().is_terminal();

        let resolved = resolve_trip_locations(
            &trips_to_tokens,
            &gazetteer_engine,
            &db,
            &mut stdin,
            &mut stdout,
            is_interactive,
            args.location.as_deref(),
        )?;

        // Apply strict 4-tier location precedence:
        // 1. Embedded EXIF GPS (immutable)
        // 2. Explicit image-level override (bundle_locations table)
        // 3. Hierarchical subdirectory/parent override (directory_locations table)
        // 4. Resolved trip-level gazetteer match
        for bundle in &mut all_discovered {
            let _ = crate::location::resolver::apply_location_precedence(bundle, &db);

            if bundle.gps_coords.is_none() {
                if let Some(loc) = resolved.get(&bundle.trip_folder_name) {
                    bundle.resolved_location_name = Some(loc.name.clone());
                    bundle.gps_coords = Some(GpsCoordinate {
                        latitude: loc.latitude,
                        longitude: loc.longitude,
                        source: LocationSource::TripFolderGazetteer,
                    });
                    if !loc.region_code.is_empty() {
                        bundle_regions.insert(bundle.bundle_id.clone(), loc.region_code.clone());
                    }
                }
            } else if bundle.resolved_location_name.is_some() {
                // If region_code exists in db, record it
                if let Ok(Some(cached_loc)) = db.get_bundle_location(&bundle.bundle_id) {
                    if !cached_loc.region_code.is_empty() {
                        bundle_regions.insert(bundle.bundle_id.clone(), cached_loc.region_code);
                    }
                } else if let Ok(Some(cached_loc)) = db.get_hierarchical_directory_location(
                    bundle
                        .relative_path
                        .as_deref()
                        .unwrap_or(&bundle.primary_image),
                ) {
                    if !cached_loc.region_code.is_empty() {
                        bundle_regions.insert(bundle.bundle_id.clone(), cached_loc.region_code);
                    }
                }
            }
        }
    }

    // Ensure any remaining bundles have precedence applied
    for bundle in &mut all_discovered {
        let _ = crate::location::resolver::apply_location_precedence(bundle, &db);
        if !bundle_regions.contains_key(&bundle.bundle_id) {
            if let Ok(Some(loc)) = db.get_bundle_location(&bundle.bundle_id) {
                if !loc.region_code.is_empty() {
                    bundle_regions.insert(bundle.bundle_id.clone(), loc.region_code);
                }
            } else if let Ok(Some(loc)) = db.get_hierarchical_directory_location(
                bundle
                    .relative_path
                    .as_deref()
                    .unwrap_or(&bundle.primary_image),
            ) {
                if !loc.region_code.is_empty() {
                    bundle_regions.insert(bundle.bundle_id.clone(), loc.region_code);
                }
            } else if let Ok(Some(loc)) = db.get_directory_location(&bundle.trip_folder_name) {
                if !loc.region_code.is_empty() {
                    bundle_regions.insert(bundle.bundle_id.clone(), loc.region_code);
                }
            } else if let Some(coords) = bundle.gps_coords {
                // Infer nearest granular region from raw GPS coordinates within 300km territorial cutoff
                if let Some((nearest_entry, _dist_km)) =
                    gazetteer_engine.find_nearest(coords.latitude, coords.longitude, Some(300.0))
                {
                    if !nearest_entry.region_code.is_empty() {
                        bundle_regions
                            .insert(bundle.bundle_id.clone(), nearest_entry.region_code.clone());
                    }
                }
            }
        }
    }

    // Regions keyed by bundle id for every discovered bundle. Bio priors still use `bundle_regions`
    // only; this map exists so region refreshes are neither confined to new bundles nor to the
    // EXIF-less ones the gazetteer pass above walks.
    let regions_for_all_bundles: std::collections::HashMap<String, String> = all_discovered
        .iter()
        .filter_map(|bundle| {
            regions_for_bundle(bundle, &bundle_regions, &gazetteer_engine, &db)
                .map(|r| (bundle.bundle_id.clone(), r))
        })
        .collect();

    // Reconcile any manual filesystem moves in the output directory (hierarchy mode)
    if args.mode == OrganizationMode::HierarchicalHardlinkHierarchy
        && operating_root.exists()
        && !existing_bundle_map.is_empty()
    {
        match crate::organizer::reconcile_manual_disk_moves(
            &operating_root,
            &db,
            &mut existing_bundle_map,
        ) {
            Ok(count) => {
                _reconciled_moves_count += count;
                if count > 0 {
                    println!(
                        "Reconciliation: Reconciled {count} manual filesystem move(s) into durable SQLite overrides."
                    );
                }
            }
            Err(e) => {
                eprintln!("Warning: Failed to reconcile manual filesystem moves: {e}");
            }
        }
    }

    // Partition into new vs cached bundles using bundle_id, source_inode, relative_path, or portable key
    let mut new_bundles = Vec::new();
    let mut cached_items = std::collections::HashMap::new();

    for bundle in &all_discovered {
        if let Some((existing_decision, old_bundle)) = existing_bundle_map.get_by_bundle(bundle) {
            if crate::organizer::should_reclassify_bundle(
                bundle,
                existing_decision,
                old_bundle,
                args.reclassify,
            ) {
                new_bundles.push(bundle);
            } else {
                let posteriors: Vec<(String, f32)> = existing_decision
                    .top_predictions
                    .iter()
                    .map(|p| (p.taxon_id.clone(), p.combined_score))
                    .collect();

                cached_items.insert(
                    bundle.bundle_id.clone(),
                    ClassifiedBundleItem {
                        bundle_id: bundle.bundle_id.clone(),
                        trip_folder: bundle.trip_folder_name.clone(),
                        capture_timestamp_ms: bundle.capture_timestamp_ms,
                        detection_confidence: existing_decision.detection_confidence,
                        bbox_norm: existing_decision.bbox_xyxy_norm,
                        embedding: Vec::new(),
                        top_predictions: existing_decision.top_predictions.clone(),
                        posteriors,
                    },
                );
            }
        } else {
            new_bundles.push(bundle);
        }
    }

    if !existing_bundle_map.is_empty() {
        println!(
            "Manifest status: {} bundles already cached, {} new/reclassified bundles detected to process.",
            cached_items.len(),
            new_bundles.len()
        );
    }

    let latest_mode = db.get_latest_run_mode().unwrap_or(None);
    let mode_matches = match latest_mode {
        Some(m) => m == args.mode,
        None => true,
    };

    // A forced region refresh must fetch even on a fully cached trip (the Ranthambore
    // scenario): run it before the early return, covering every discovered bundle's
    // region. Classification is not re-run; catalog regeneration below stays.
    let pre_refresh_models_dir =
        resolve_or_prompt_models_dir(args.models_dir.clone(), args.no_prompt)?;
    let mut region_cache_directory: Option<PathBuf> = None;
    if args.update_region_cache {
        let all_selected: Vec<&AssetBundle> = all_discovered.iter().collect();
        region_cache_directory = refresh_region_checklists(
            args,
            pre_refresh_models_dir.as_deref(),
            &all_selected,
            &regions_for_all_bundles,
        );
        if new_bundles.is_empty() && !existing_bundle_map.is_empty() && mode_matches {
            println!(
                "[avicull] Region cache refreshed; cached bundles were not reclassified. Pair with --reclassify to relabel cached bundles using the refreshed lists."
            );
        }
    }

    if !existing_bundle_map.is_empty() && new_bundles.is_empty() && mode_matches {
        check_cancelled(cancel, "Catalog generation")?;
        emit_progress(
            progress,
            "catalog",
            0,
            Some(1),
            "Regenerating HTML catalog",
            false,
        );
        check_cancelled(cancel, "Catalog generation")?;
        let trip_name = args
            .input
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Avian Photos");
        println!(
            "Generating standalone offline HTML photo catalog at '{}'...",
            operating_root.join(DEFAULT_CATALOG_FILENAME).display()
        );
        crate::organizer::regenerate_catalog_from_manifest(
            &db,
            &operating_root,
            Some(trip_name),
            Some(args.mode),
        )?;
        emit_progress(
            progress,
            "catalog",
            1,
            Some(1),
            "Regenerated HTML catalog",
            false,
        );
        check_cancelled(cancel, "Catalog generation")?;

        let unclassified_count = cached_items
            .values()
            .filter(|item| item.detection_confidence == 0.0 && item.top_predictions.is_empty())
            .count();
        if unclassified_count > 0 && !args.reclassify {
            println!(
                "Tip: {unclassified_count} cached photos have no bird detected. Pass `--reclassify --reclassify-mode forced` (or `--force`) to re-run full neural bird detection."
            );
        }

        if let Ok(sig) = crate::scanner::probe::compute_directory_signature(&args.input) {
            let _ = db.set_directory_sync_state(".", &sig);
        }

        emit_progress(
            progress,
            "organize",
            1,
            None,
            "All bundles already up to date",
            false,
        );
        check_cancelled(cancel, "Organize")?;
        println!(
            "✓ All {} photo bundles are already up to date in '{}'.",
            all_discovered.len(),
            operating_root.display()
        );
        return Ok(());
    }

    let models_dir = pre_refresh_models_dir;

    // Forces refresh every region; otherwise only the regions of the bundles about to classify.
    // The forced case already refreshed above (before the fully-cached early return).
    let selected: Vec<&AssetBundle> = if args.update_region_cache {
        all_discovered.iter().collect()
    } else {
        let new_ids: std::collections::HashSet<&str> =
            new_bundles.iter().map(|b| b.bundle_id.as_str()).collect();
        all_discovered
            .iter()
            .filter(|bundle| new_ids.contains(bundle.bundle_id.as_str()))
            .collect()
    };
    let region_cache_directory = region_cache_directory.or_else(|| {
        refresh_region_checklists(
            args,
            models_dir.as_deref(),
            &selected,
            &regions_for_all_bundles,
        )
    });

    let conf_mode: ConfidenceMode = args.confidence_mode.parse().map_err(|e| anyhow!("{e}"))?;

    // Initialize models only if we have new bundles to process
    let detector: Box<dyn BirdDetector> = if let Some(ref m_dir) = models_dir {
        let yolo_path = m_dir.join("yolo11m.onnx");
        if yolo_path.exists() {
            Box::new(OrtBirdDetector::new(&yolo_path)?)
        } else {
            Box::new(MockBirdDetector::new(vec![]))
        }
    } else {
        Box::new(MockBirdDetector::new(vec![]))
    };

    let classifier: Box<dyn SpeciesClassifier> = if let Some(ref m_dir) = models_dir {
        Box::new(OrtSpeciesClassifier::new(m_dir)?)
    } else {
        Box::new(MockSpeciesClassifier::new(vec![]))
    };

    let detector = Arc::new(detector);
    let classifier = Arc::new(classifier);

    let max_cache_bytes = crate::organizer::chunk::parse_size_budget(&args.max_cache_size)?;
    let new_bundles_owned: Vec<AssetBundle> = new_bundles.iter().map(|&b| b.clone()).collect();
    let total_new_bundles = new_bundles_owned.len();
    let chunks = crate::organizer::chunk::partition_into_chunks(
        new_bundles_owned,
        max_cache_bytes,
        storage_backend.as_ref(),
    );
    let total_chunks = chunks.len();
    check_cancelled(cancel, "Classification")?;
    emit_progress(
        progress,
        "classify",
        0,
        Some(total_new_bundles),
        "Classifying new bundles",
        false,
    );
    check_cancelled(cancel, "Classification")?;

    let mut new_classified = std::collections::HashMap::new();
    let mut total_space_saved_bytes = 0u64;
    let mut bundle_dataless_map: std::collections::HashMap<String, bool> =
        std::collections::HashMap::new();
    let mut failed_bundle_ids = Vec::new();

    let run_id = format!("run-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S"));
    let mode_str = match args.mode {
        OrganizationMode::InPlace => "in_place",
        OrganizationMode::InPlaceRename => "in_place_rename",
        OrganizationMode::HierarchicalHardlinkHierarchy => "hierarchy",
    };
    let config_json = serde_json::to_string(&serde_json::json!({
        "mode": mode_str,
        "min_confidence": args.min_confidence,
        "confidence_mode": args.confidence_mode,
    }))?;
    db.record_run(
        &run_id,
        &args.input,
        &operating_root,
        args.dry_run,
        &config_json,
    )?;

    for (chunk_idx, chunk) in chunks.into_iter().enumerate() {
        check_cancelled(cancel, "Classification")?;
        println!(
            "Processing chunk {}/{} ({} bundles, cache budget: {})...",
            chunk_idx + 1,
            total_chunks,
            chunk.len(),
            args.max_cache_size
        );

        // Materialize dataless cloud files with retry resilience and record locality for later eviction
        let outcome = crate::organizer::materialize_chunk_with_retry(
            &chunk,
            storage_backend.as_ref(),
            &db,
            &run_id,
            std::time::Duration::from_millis(1500),
        );

        total_space_saved_bytes += outcome.space_saved_bytes;
        for (b, was_dl) in outcome
            .successful_bundles
            .iter()
            .zip(outcome.was_dataless_flags.iter())
        {
            bundle_dataless_map.insert(b.bundle_id.clone(), *was_dl);
        }
        failed_bundle_ids.extend(outcome.failed_bundle_ids);

        let processable_chunk = outcome.successful_bundles;
        if processable_chunk.is_empty() {
            continue;
        }

        // Inspect locality for eviction after classification
        let localities: Vec<_> = processable_chunk
            .iter()
            .map(|b| {
                storage_backend
                    .inspect_locality(&b.primary_image)
                    .unwrap_or(crate::storage::FileLocality {
                        is_dataless: false,
                        pre_existing_local: true,
                        file_size_bytes: 0,
                    })
            })
            .collect();

        // Run classification on chunk
        let chunk_refs: Vec<&AssetBundle> = processable_chunk.iter().collect();
        let chunk_classified = if let Some(ref m_dir) = models_dir {
            let has_infer_script =
                crate::classifier::resolve_inference_script().is_ok_and(|p| p.is_file());
            if m_dir.join("species_embeddings.safetensors").exists() && has_infer_script {
                match run_batch_inference(
                    &chunk_refs,
                    m_dir,
                    args.min_detect,
                    args.geo_prior_weight,
                    &bundle_regions,
                    region_cache_directory.as_deref(),
                ) {
                    Ok(res) => res,
                    Err(e) => {
                        eprintln!("Warning: Real inference error ({e}), using fallback: {e}");
                        run_fallback_parallel_classification(
                            &chunk_refs,
                            &detector,
                            &classifier,
                            args.min_detect,
                            args.geo_prior_weight,
                            &bundle_regions,
                        )
                    }
                }
            } else {
                run_fallback_parallel_classification(
                    &chunk_refs,
                    &detector,
                    &classifier,
                    args.min_detect,
                    args.geo_prior_weight,
                    &bundle_regions,
                )
            }
        } else {
            run_fallback_parallel_classification(
                &chunk_refs,
                &detector,
                &classifier,
                args.min_detect,
                args.geo_prior_weight,
                &bundle_regions,
            )
        };

        // Extract embedded preview for RAW formats if companion missing
        let unhidden_previews = operating_root
            .join(crate::catalog::CATALOG_FILES_DIR)
            .join("previews");
        let legacy_previews = operating_root
            .join(crate::catalog::LEGACY_CATALOG_FILES_DIR)
            .join("previews");
        let previews_dir = if unhidden_previews.is_dir()
            && std::fs::read_dir(&unhidden_previews)
                .map_or(0, |entries| entries.flatten().take(1).count())
                > 0
        {
            unhidden_previews
        } else if legacy_previews.is_dir() {
            legacy_previews
        } else {
            unhidden_previews
        };
        let raw_bundles_to_extract: Vec<_> = processable_chunk
            .iter()
            .filter(|b| {
                let is_web = b
                    .primary_image
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| {
                        matches!(e.to_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp")
                    });
                !is_web && b.companion_images.is_empty()
            })
            .collect();

        if !raw_bundles_to_extract.is_empty() {
            let _ = std::fs::create_dir_all(&previews_dir);
            let raw_total = raw_bundles_to_extract.len();
            if args.verbose || raw_total > 5 {
                println!(
                    "  Extracting embedded preview JPEGs for {raw_total} RAW photo bundle(s)..."
                );
            }
            for (idx, bundle) in raw_bundles_to_extract.iter().enumerate() {
                check_cancelled(cancel, "Preview extraction")?;
                let preview_path = previews_dir.join(format!("{}.webp", bundle.original_stem));
                let legacy_jpg_path = previews_dir.join(format!("{}.jpg", bundle.original_stem));
                if !preview_path.exists() && !legacy_jpg_path.exists() {
                    if let Ok(raw_bytes) = std::fs::read(&bundle.primary_image) {
                        if let Some(preview_bytes) = extract_embedded_jpeg_preview(&raw_bytes) {
                            let _ = crate::catalog::write_webp_preview_from_bytes(
                                &preview_bytes,
                                &preview_path,
                            );
                        }
                    }
                }
                if args.verbose && ((idx + 1).is_multiple_of(50) || (idx + 1) == raw_total) {
                    println!("    Extracted previews: {}/{}...", idx + 1, raw_total);
                }
            }
        }

        // Evict downloaded cloud files for this chunk to honor max cache budget
        for (bundle, loc) in processable_chunk.iter().zip(localities.iter()) {
            let _ = storage_backend.evict_if_downloaded(&bundle.primary_image, loc);
        }

        new_classified.extend(chunk_classified);
        emit_progress(
            progress,
            "classify",
            new_classified.len(),
            Some(total_new_bundles),
            "Classified bundles",
            false,
        );
        check_cancelled(cancel, "Classification")?;
    }
    check_cancelled(cancel, "Burst consensus")?;

    // Filter all_discovered to exclude any bundles that failed to download
    let processable_discovered: Vec<AssetBundle> = all_discovered
        .into_iter()
        .filter(|b| !failed_bundle_ids.contains(&b.bundle_id))
        .collect();

    // Assemble all classified items in processable_discovered order
    let mut all_classified_items = Vec::with_capacity(processable_discovered.len());
    for bundle in &processable_discovered {
        if let Some(item) = new_classified.get(&bundle.bundle_id) {
            all_classified_items.push(item.clone());
        } else if let Some(item) = cached_items.get(&bundle.bundle_id) {
            all_classified_items.push(item.clone());
        }
    }

    emit_progress(
        progress,
        "burst",
        0,
        Some(1),
        "Applying burst clustering and consensus smoothing",
        false,
    );
    check_cancelled(cancel, "Burst consensus")?;
    println!("Applying burst clustering and consensus smoothing...");
    let mut decisions = smooth_burst_consensus(
        &all_classified_items,
        args.burst_window_ms,
        0.80,
        conf_mode,
        args.min_confidence,
    );
    emit_progress(
        progress,
        "burst",
        1,
        Some(1),
        "Burst consensus complete",
        false,
    );
    check_cancelled(cancel, "Burst consensus")?;
    let unique_bursts = decisions
        .iter()
        .filter_map(|d| d.burst_id.as_deref())
        .collect::<std::collections::HashSet<_>>()
        .len();
    println!(
        "✓ Formed {} burst clusters across {} photo bundles.",
        unique_bursts,
        decisions.len()
    );

    // Preserve user manual overrides across burst consensus and re-runs (unless --reclassify-mode forced-all was passed)
    if !(args.reclassify && args.reclassify_mode == ReclassifyMode::ForcedAll) {
        for (bundle, decision) in processable_discovered.iter().zip(decisions.iter_mut()) {
            if let Some((existing_dec, _)) = existing_bundle_map.get_by_bundle(bundle) {
                if existing_dec.is_human_reviewed() {
                    decision
                        .classification
                        .clone_from(&existing_dec.classification);
                    decision.routing_tier = existing_dec.routing_tier;
                    decision.final_confidence = existing_dec.final_confidence;
                    decision.detection_confidence = existing_dec.detection_confidence;
                    decision.bbox_xyxy_norm = existing_dec.bbox_xyxy_norm;
                    decision.frame_confidence = existing_dec.frame_confidence;
                    decision.burst_id = existing_dec.burst_id.clone();
                    decision
                        .top_predictions
                        .clone_from(&existing_dec.top_predictions);
                    decision.is_user_override = existing_dec.has_user_override();
                    decision.review_state = existing_dec.review_state;
                }
            }
        }
    }

    let was_dataless_flags: Vec<bool> = processable_discovered
        .iter()
        .map(|b| {
            bundle_dataless_map
                .get(&b.bundle_id)
                .copied()
                .unwrap_or(false)
        })
        .collect();
    persist_organize_decisions(
        &db,
        &run_id,
        &decisions,
        &processable_discovered,
        &was_dataless_flags,
        &all_classified_items,
        progress,
        cancel,
    )?;

    let mut catalog_items = Vec::with_capacity(processable_discovered.len());
    let mut total_ops_count = 0usize;
    let total_apply = processable_discovered.len();
    check_cancelled(cancel, "Apply")?;
    emit_progress(
        progress,
        "apply",
        0,
        Some(total_apply),
        "Applying organization decisions",
        false,
    );
    check_cancelled(cancel, "Apply")?;

    if args.mode == OrganizationMode::InPlace {
        println!(
            "In-place non-destructive cataloging: keeping source files untouched in '--input'..."
        );
        for (idx, (bundle, decision)) in processable_discovered
            .iter()
            .zip(decisions.iter())
            .enumerate()
        {
            check_cancelled(cancel, "Apply")?;
            let cat_item = CatalogItem::from_bundle_and_decision(
                bundle,
                decision,
                Some(bundle.primary_image.clone()),
                Some(bundle.companion_images.clone()),
                Some(bundle.sidecar_files.clone()),
            );
            catalog_items.push(cat_item);
            if args.verbose || (idx + 1).is_multiple_of(50) || (idx + 1) == total_apply {
                emit_progress(
                    progress,
                    "apply",
                    idx + 1,
                    Some(total_apply),
                    "Applied organization decisions",
                    false,
                );
            }
        }
    } else if args.mode == OrganizationMode::InPlaceRename {
        let total_renames = processable_discovered.len();
        println!(
            "Executing in-place file renames for {total_renames} bundles (dry_run: {})...",
            args.dry_run
        );
        for (idx, (bundle, decision)) in processable_discovered
            .iter()
            .zip(decisions.iter())
            .enumerate()
        {
            check_cancelled(cancel, "Apply")?;
            let renames = if decision.routing_tier == RoutingTier::NoBirdDetected {
                // Bundles where no bird is detected are preserved in-place without renaming.
                Vec::new()
            } else if !args.dry_run {
                let species_name = match decision.routing_tier {
                    RoutingTier::ConfirmedSpecies => {
                        if let Some(top) = decision.top_predictions.first().filter(|t| {
                            !decision.is_human_reviewed()
                                || t.folder_slug == decision.assigned_species_slug()
                        }) {
                            top.common_name.clone()
                        } else {
                            decision.assigned_species_slug().to_string()
                        }
                    }
                    RoutingTier::NeedsReview => {
                        if let Some(top) = decision.top_predictions.first().filter(|t| {
                            !decision.is_human_reviewed()
                                || t.folder_slug == decision.assigned_species_slug()
                        }) {
                            format!("Needs_Review_{}", top.common_name)
                        } else {
                            format!("Needs_Review_{}", decision.assigned_species_slug())
                        }
                    }
                    RoutingTier::NoBirdDetected => unreachable!(),
                };
                let category_val = resolve_category_for_decision(decision);
                let category_str = if category_val == AssetCategory::NoSubjectDetected {
                    ""
                } else {
                    category_val.as_str()
                };
                execute_inplace_bundle_rename_with_category(
                    bundle,
                    category_str,
                    &species_name,
                    None,
                    None,
                )?
            } else {
                Vec::new()
            };

            for (orig, renamed) in &renames {
                db.record_inplace_rename(&run_id, orig, renamed)?;
            }
            total_ops_count += renames.len();

            if args.verbose || (idx + 1).is_multiple_of(50) || (idx + 1) == total_renames {
                println!(
                    "  Renamed {}/{} bundles ({} operations recorded)...",
                    idx + 1,
                    total_renames,
                    total_ops_count
                );
                emit_progress(
                    progress,
                    "apply",
                    idx + 1,
                    Some(total_apply),
                    "Renamed bundles in place",
                    false,
                );
            }

            let rename_map: std::collections::HashMap<_, _> = renames.into_iter().collect();

            let new_primary = rename_map
                .get(&bundle.primary_image)
                .cloned()
                .unwrap_or_else(|| bundle.primary_image.clone());
            let new_companions: Vec<PathBuf> = bundle
                .companion_images
                .iter()
                .map(|p| rename_map.get(p).cloned().unwrap_or_else(|| p.clone()))
                .collect();
            let new_sidecars: Vec<PathBuf> = bundle
                .sidecar_files
                .iter()
                .map(|p| rename_map.get(p).cloned().unwrap_or_else(|| p.clone()))
                .collect();

            let cat_item = CatalogItem::from_bundle_and_decision(
                bundle,
                decision,
                Some(new_primary),
                Some(new_companions),
                Some(new_sidecars),
            );
            catalog_items.push(cat_item);
        }
        println!("✓ In-place renaming complete: {total_ops_count} operations recorded.");
    } else {
        let total_links = processable_discovered.len();
        println!(
            "Materializing hard links for {total_links} bundles into '{}' (dry_run: {})...",
            operating_root.display(),
            args.dry_run
        );
        let mut total_ops = Vec::new();
        for (idx, (bundle, decision)) in processable_discovered
            .iter()
            .zip(decisions.iter())
            .enumerate()
        {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                db.record_hardlink_operations(&total_ops)?;
                return Err(anyhow!("Organize cancelled during hardlink phase"));
            }
            let ops = materialize_bundle_hardlinks(
                bundle,
                decision,
                &operating_root,
                &run_id,
                args.dry_run,
            )?;

            let prim_dest = ops
                .iter()
                .find(|op| op.source_path == bundle.primary_image)
                .map(|op| op.dest_path.clone());
            let comp_dests: Vec<PathBuf> = bundle
                .companion_images
                .iter()
                .filter_map(|comp| {
                    ops.iter()
                        .find(|op| op.source_path == *comp)
                        .map(|op| op.dest_path.clone())
                })
                .collect();
            let sidecar_dests: Vec<PathBuf> = bundle
                .sidecar_files
                .iter()
                .filter_map(|sc| {
                    ops.iter()
                        .find(|op| op.source_path == *sc)
                        .map(|op| op.dest_path.clone())
                })
                .collect();

            let cat_item = CatalogItem::from_bundle_and_decision(
                bundle,
                decision,
                prim_dest,
                Some(comp_dests),
                Some(sidecar_dests),
            );
            catalog_items.push(cat_item);

            total_ops.extend(ops);

            if args.verbose || (idx + 1).is_multiple_of(50) || (idx + 1) == total_links {
                println!(
                    "  Hardlinked {}/{} bundles ({} links created)...",
                    idx + 1,
                    total_links,
                    total_ops.len()
                );
                emit_progress(
                    progress,
                    "apply",
                    idx + 1,
                    Some(total_apply),
                    "Hardlinked bundles",
                    false,
                );
            }
        }
        total_ops_count = total_ops.len();
        db.record_hardlink_operations(&total_ops)?;
        println!("✓ Hardlink materialization complete: {total_ops_count} links created.");
    }

    check_cancelled(cancel, "Apply")?;
    db.complete_run(&run_id)?;

    check_cancelled(cancel, "Catalog generation")?;
    maybe_migrate_legacy_previews(&operating_root);

    emit_progress(
        progress,
        "catalog",
        0,
        Some(1),
        "Generating offline HTML catalog",
        false,
    );
    check_cancelled(cancel, "Catalog generation")?;
    let catalog_path = operating_root.join(DEFAULT_CATALOG_FILENAME);
    let trip_name = args
        .input
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Avian Photos");
    println!(
        "Generating standalone offline HTML photo catalog at '{}'...",
        catalog_path.display()
    );
    generate_html_catalog(trip_name, &catalog_items, args.mode, &catalog_path)?;
    emit_progress(
        progress,
        "catalog",
        1,
        Some(1),
        "Generated offline HTML catalog",
        false,
    );
    check_cancelled(cancel, "Catalog generation")?;

    let sig = crate::scanner::probe::compute_directory_signature(&args.input)?;
    db.set_directory_sync_state(".", &sig)?;

    let confirmed = decisions
        .iter()
        .filter(|d| d.routing_tier == RoutingTier::ConfirmedSpecies)
        .count();
    let review = decisions
        .iter()
        .filter(|d| d.routing_tier == RoutingTier::NeedsReview)
        .count();
    let no_bird = decisions
        .iter()
        .filter(|d| d.routing_tier == RoutingTier::NoBirdDetected)
        .count();

    println!(
        "✓ Done! Confirmed: {confirmed}, Needs Review: {review}, No Bird: {no_bird}. Operations: {total_ops_count}"
    );

    // Summary reporting for processed photos and selective eviction savings
    let processed_count = processable_discovered.len();
    let pending_count = failed_bundle_ids.len();
    let space_saved_gb = total_space_saved_bytes as f64 / (1024.0 * 1024.0 * 1024.0);

    if pending_count > 0 || total_space_saved_bytes > 0 {
        println!(
            "Organization complete: {processed_count} photos processed, {pending_count} pending retry."
        );
        println!("Disk space saved via selective eviction: {space_saved_gb:.1} GB.");
        if pending_count > 0 {
            println!(
                "Note: {} photos encountered download timeouts. Re-run 'avicull organize --input \"{}\"' to process pending photos.",
                pending_count,
                args.input.display()
            );
        }
    }

    emit_progress(
        progress,
        "organize",
        1,
        None,
        "Organize pipeline complete",
        false,
    );
    check_cancelled(cancel, "Organize")?;

    Ok(())
}

/// Executes a SQLite savepoint control statement on the manifest connection.
fn execute_manifest_savepoint(db: &ManifestDb, statement: &str) -> Result<()> {
    let conn = db
        .raw_conn()
        .lock()
        .map_err(|e| anyhow!("Failed to lock manifest database: {e}"))?;
    conn.execute_batch(statement)
        .with_context(|| format!("Failed to execute manifest savepoint statement: {statement}"))?;
    Ok(())
}

/// Persists bundle rows and decisions atomically within a savepoint, honoring progress and
/// cancellation so an interrupted batch never leaves partial decisions behind.
#[allow(clippy::too_many_arguments)]
fn persist_organize_decisions(
    db: &ManifestDb,
    run_id: &str,
    decisions: &[crate::types::BundleDecision],
    processable_discovered: &[AssetBundle],
    was_dataless_flags: &[bool],
    all_classified_items: &[ClassifiedBundleItem],
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    let total = decisions.len();
    check_cancelled(cancel, "Persist decisions")?;
    emit_progress(
        progress,
        "persist",
        0,
        Some(total),
        "Persisting bundle decisions",
        false,
    );
    check_cancelled(cancel, "Persist decisions")?;
    let embeddings_by_id: std::collections::HashMap<&str, &[f32]> = all_classified_items
        .iter()
        .filter(|item| item.embedding.len() == 512 && item.embedding.iter().any(|&v| v != 0.0))
        .map(|item| (item.bundle_id.as_str(), item.embedding.as_slice()))
        .collect();
    execute_manifest_savepoint(db, "SAVEPOINT organize_decisions_sp")?;
    let write_result = (|| -> Result<()> {
        db.record_bundles_with_locality(
            run_id,
            decisions,
            processable_discovered,
            was_dataless_flags,
        )?;
        for (idx, decision) in decisions.iter().enumerate() {
            check_cancelled(cancel, "Persist decisions")?;
            let emb = embeddings_by_id.get(decision.bundle_id.as_str()).copied();
            let category = resolve_category_for_decision(decision);
            db.insert_bundle_decision(decision, &category, emb)?;
            emit_progress(
                progress,
                "persist",
                idx + 1,
                Some(total),
                "Persisted bundle decision",
                false,
            );
        }
        check_cancelled(cancel, "Persist decisions")?;
        Ok(())
    })();
    match write_result {
        Ok(()) => execute_manifest_savepoint(db, "RELEASE SAVEPOINT organize_decisions_sp"),
        Err(err) => match execute_manifest_savepoint(
            db,
            "ROLLBACK TO SAVEPOINT organize_decisions_sp; RELEASE SAVEPOINT organize_decisions_sp",
        ) {
            Ok(()) => Err(err),
            Err(rollback_err) => Err(anyhow!(
                "{err}; failed to roll back manifest savepoint: {rollback_err}"
            )),
        },
    }
}

/// Persists reclassified decisions atomically within a savepoint, honoring progress and
/// cancellation so an interrupted reclassification batch rolls back cleanly.
fn persist_reclassified_decisions(
    db: &ManifestDb,
    existing_records: &[(crate::types::BundleDecision, AssetBundle)],
    embedding_map: &std::collections::HashMap<String, Vec<f32>>,
    updated_decisions: &[crate::types::BundleDecision],
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    let preserved_ids: std::collections::HashSet<&str> = existing_records
        .iter()
        .filter(|(dec, bundle)| {
            dec.is_human_reviewed()
                || !embedding_map
                    .get(&bundle.bundle_id)
                    .is_some_and(|e| super::reclassify::has_valid_embedding(e))
        })
        .map(|(dec, _)| dec.bundle_id.as_str())
        .collect();
    let total = updated_decisions.len();
    check_cancelled(cancel, "Reclassify write")?;
    emit_progress(
        progress,
        "reclassify-write",
        0,
        Some(total),
        "Persisting reclassified decisions",
        false,
    );
    check_cancelled(cancel, "Reclassify write")?;
    execute_manifest_savepoint(db, "SAVEPOINT reclassify_write_sp")?;
    let write_result = (|| -> Result<()> {
        for (idx, decision) in updated_decisions.iter().enumerate() {
            check_cancelled(cancel, "Reclassify write")?;
            if !preserved_ids.contains(decision.bundle_id.as_str()) {
                let emb = embedding_map
                    .get(decision.bundle_id.as_str())
                    .filter(|e| super::reclassify::has_valid_embedding(e))
                    .map(Vec::as_slice);
                let category = resolve_category_for_decision(decision);
                db.insert_bundle_decision(decision, &category, emb)?;
            }
            emit_progress(
                progress,
                "reclassify-write",
                idx + 1,
                Some(total),
                "Persisted reclassified decision",
                false,
            );
        }
        check_cancelled(cancel, "Reclassify write")?;
        Ok(())
    })();
    match write_result {
        Ok(()) => execute_manifest_savepoint(db, "RELEASE SAVEPOINT reclassify_write_sp"),
        Err(err) => match execute_manifest_savepoint(
            db,
            "ROLLBACK TO SAVEPOINT reclassify_write_sp; RELEASE SAVEPOINT reclassify_write_sp",
        ) {
            Ok(()) => Err(err),
            Err(rollback_err) => Err(anyhow!(
                "{err}; failed to roll back manifest savepoint: {rollback_err}"
            )),
        },
    }
}

/// Reads persisted 512-d visual embeddings from `bundle_decisions` without
/// running schema migrations or writing to SQLite.
///
/// Returns an empty map only when the `bundle_decisions` table or its
/// `visual_embedding` column does not yet exist. Lock poisoning, SQLite query
/// errors, and invalid embedding blob lengths are propagated as errors.
fn load_embedding_map_readonly(
    db: &ManifestDb,
) -> Result<std::collections::HashMap<String, Vec<f32>>> {
    let conn = db
        .raw_conn()
        .lock()
        .map_err(|e| anyhow!("Failed to lock manifest database: {e}"))?;

    let has_table = match conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='bundle_decisions'",
        [],
        |_| Ok(()),
    ) {
        Ok(()) => true,
        Err(rusqlite::Error::QueryReturnedNoRows) => false,
        Err(e) => return Err(anyhow!("Failed to inspect SQLite schema: {e}")),
    };
    if !has_table {
        return Ok(std::collections::HashMap::new());
    }

    let has_col = {
        let mut stmt = conn
            .prepare("PRAGMA table_info(bundle_decisions)")
            .context("Failed to inspect bundle_decisions columns")?;
        let mut rows = stmt
            .query([])
            .context("Failed to query bundle_decisions columns")?;
        let mut found = false;
        while let Some(row) = rows
            .next()
            .context("Failed to read bundle_decisions column metadata")?
        {
            let name: String = row.get(1).context("Failed to read column name")?;
            if name == "visual_embedding" {
                found = true;
                break;
            }
        }
        found
    };
    if !has_col {
        return Ok(std::collections::HashMap::new());
    }

    let mut stmt = conn
        .prepare(
            "SELECT bundle_id, visual_embedding FROM bundle_decisions WHERE visual_embedding IS NOT NULL",
        )
        .context("Failed to prepare bundle_decisions embedding query")?;
    let rows = stmt
        .query_map([], |row| {
            let id: String = row.get(0)?;
            let blob: Vec<u8> = row.get(1)?;
            Ok((id, blob))
        })
        .context("Failed to query bundle_decisions embeddings")?;

    let mut map = std::collections::HashMap::new();
    for row_res in rows {
        let (id, blob) = row_res.context("Failed to read visual_embedding row")?;
        let emb = crate::db::deserialize_embedding_512(&blob)
            .with_context(|| format!("Invalid 512-d visual embedding for bundle '{id}'"))?;
        map.insert(id, emb);
    }
    Ok(map)
}

/// Pure scoring helper shared by [`reclassify_from_cached_embeddings`] and
/// [`preview_reclassify`]. Re-ranks stored predictions under `checklists` and
/// re-runs burst consensus smoothing only for scoreable bundles (not
/// human-reviewed via [`BundleDecision::is_human_reviewed`] and backed by a
/// valid non-zero 512-d embedding). All other decisions are preserved verbatim
/// so preview and apply never diverge.
pub(crate) fn score_cached_reclassify(
    existing_records: &[(crate::types::BundleDecision, AssetBundle)],
    embedding_map: &std::collections::HashMap<String, Vec<f32>>,
    checklists: &std::collections::HashMap<String, std::collections::HashSet<String>>,
    geo_prior_weight: f32,
    burst_window_ms: i64,
    conf_mode: ConfidenceMode,
    min_confidence: f32,
) -> Vec<crate::types::BundleDecision> {
    let mut classified_items = Vec::new();
    for (dec, bundle) in existing_records {
        let has_valid_emb = embedding_map
            .get(&bundle.bundle_id)
            .is_some_and(|e| super::reclassify::has_valid_embedding(e));
        if dec.is_human_reviewed() || !has_valid_emb {
            continue;
        }
        let mut reranked = dec.top_predictions.clone();
        apply_refreshed_prior_to_predictions(&mut reranked, bundle, checklists, geo_prior_weight);
        reranked.sort_by(|a, b| {
            b.combined_score
                .partial_cmp(&a.combined_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let posteriors: Vec<(String, f32)> = reranked
            .iter()
            .map(|p| (p.taxon_id.clone(), p.combined_score))
            .collect();
        let emb = embedding_map
            .get(&bundle.bundle_id)
            .cloned()
            .unwrap_or_default();

        classified_items.push(ClassifiedBundleItem {
            bundle_id: bundle.bundle_id.clone(),
            trip_folder: bundle.trip_folder_name.clone(),
            capture_timestamp_ms: bundle.capture_timestamp_ms,
            detection_confidence: dec.detection_confidence,
            bbox_norm: dec.bbox_xyxy_norm,
            embedding: emb,
            top_predictions: reranked,
            posteriors,
        });
    }

    let rescored_by_id: std::collections::HashMap<String, crate::types::BundleDecision> =
        smooth_burst_consensus(
            &classified_items,
            burst_window_ms,
            0.80,
            conf_mode,
            min_confidence,
        )
        .into_iter()
        .map(|d| (d.bundle_id.clone(), d))
        .collect();

    existing_records
        .iter()
        .map(|(existing_dec, _)| {
            rescored_by_id
                .get(existing_dec.bundle_id.as_str())
                .cloned()
                .unwrap_or_else(|| super::reclassify::restore_human_reviewed_decision(existing_dec))
        })
        .collect()
}

/// Computes a non-mutating reclassification preview against cached SQLite
/// decisions and 512-d visual embeddings using the same scoring helper as
/// [`reclassify_from_cached_embeddings`].
///
/// Guarantees zero SQLite writes, zero filesystem mutations, zero stdin prompts,
/// and zero network refreshes. Human-reviewed rows
/// ([`crate::types::BundleDecision::is_human_reviewed`]) and rows lacking a
/// valid 512-d embedding are returned unchanged with `changed == false`.
///
/// # Arguments
/// * `db` - Open [`ManifestDb`] to read existing bundles, decisions, and embeddings from.
/// * `_operating_root` - Active archive/hierarchy root directory.
/// * `args` - Reclassification configuration (`&OrganizeArgs`, `&OrganizeConfig`, or owned).
///
/// # Returns
/// Deterministic list of [`super::reclassify::ReclassifyDiffRow`] sorted by `bundle_id`.
///
/// # Errors
/// Returns an error if reading bundles or embeddings from SQLite fails, an
/// embedding blob is malformed, or `confidence_mode` is invalid.
pub fn preview_reclassify<'a>(
    db: &ManifestDb,
    _operating_root: &Path,
    args: impl Into<std::borrow::Cow<'a, OrganizeConfig>>,
) -> Result<Vec<super::reclassify::ReclassifyDiffRow>> {
    let args = args.into();
    let args = args.as_ref();
    let existing_records = db.get_all_bundles(None)?;
    if existing_records.is_empty() {
        return Ok(Vec::new());
    }

    let conf_mode: ConfidenceMode = args.confidence_mode.parse().map_err(|e| anyhow!("{e}"))?;
    let models_dir = resolve_models_dir_readonly(args.models_dir.clone(), true)?;
    let mut readonly_args = args.clone();
    readonly_args.dry_run = true;
    readonly_args.update_region_cache = false;
    readonly_args.no_prompt = true;
    let checklists = fast_prior_checklists(models_dir.as_deref(), &readonly_args);
    let embedding_map = load_embedding_map_readonly(db)?;

    let proposed_decisions = score_cached_reclassify(
        &existing_records,
        &embedding_map,
        &checklists,
        args.geo_prior_weight,
        args.burst_window_ms,
        conf_mode,
        args.min_confidence,
    );

    Ok(super::reclassify::build_reclassify_diff_rows(
        &existing_records,
        &proposed_decisions,
        &embedding_map,
    ))
}

/// Re-evaluates species assignments, priors, and confidence thresholds directly from
/// cached predictions and stored visual embeddings in SQLite without touching raw files
/// or executing neural network models.
///
/// # Arguments
/// * `db` - Active manifest database connection.
/// * `operating_root` - Root directory where `catalog.html` and assets reside.
/// * `args` - Organize arguments containing thresholds (`min_confidence`), burst window, and mode.
///
/// # Errors
/// Returns an error if reading from SQLite fails, an embedding blob is malformed,
/// burst consensus smoothing fails, or writing updated decisions or HTML catalog fails.
pub fn reclassify_from_cached_embeddings(
    db: &ManifestDb,
    operating_root: &Path,
    args: &OrganizeConfig,
) -> Result<()> {
    reclassify_from_cached_embeddings_with_control(db, operating_root, args, None, None)
}

/// Re-evaluates cached predictions and embeddings with progress reporting and cooperative
/// cancellation control.
///
/// # Cancellation and partial-run contract
/// Cancellation before or during `persist_reclassified_decisions` rolls back that uncommitted
/// savepoint. Once decisions commit, cancellation observed during `reclassify-sync` (or before
/// catalog generation) returns an error with the updated decisions durably persisted, disk
/// hierarchy sync possibly applied to only a prefix of changed bundles, and `catalog.html` not
/// regenerated. Callers must treat that error as a partial run and re-run fast reclassification
/// (or a full sync) to bring disk links and the catalog back into agreement with the manifest.
///
/// # Arguments
/// * `db` - Active manifest database connection.
/// * `operating_root` - Root directory where `catalog.html` and assets reside.
/// * `args` - Organize arguments containing thresholds (`min_confidence`), burst window, and mode.
/// * `progress` - Optional progress event callback sink.
/// * `cancel` - Optional cooperative cancellation token checked before and during writes.
///
/// # Errors
/// Returns an error if cancelled, reading/writing SQLite fails, an embedding blob is malformed,
/// or writing the HTML catalog fails.
pub(crate) fn reclassify_from_cached_embeddings_with_control(
    db: &ManifestDb,
    operating_root: &Path,
    args: &OrganizeConfig,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Reclassify")?;
    let existing_records = db.get_all_bundles(None)?;
    if existing_records.is_empty() {
        bail!(
            "No existing bundles found in manifest database at '{}' to reclassify.",
            operating_root.display()
        );
    }
    let total = existing_records.len();
    emit_progress(
        progress,
        "reclassify",
        0,
        Some(total),
        "Fast reclassification starting",
        false,
    );
    check_cancelled(cancel, "Reclassify")?;

    println!(
        "⚡ Fast software re-classification: re-scoring {} bundles from SQLite...",
        existing_records.len()
    );

    let fast_models_dir = if args.dry_run {
        resolve_models_dir_readonly(args.models_dir.clone(), true)?
    } else {
        resolve_or_prompt_models_dir(args.models_dir.clone(), args.no_prompt)?
    };
    check_cancelled(cancel, "Reclassify")?;
    let mut checklist_args = args.clone();
    if args.dry_run {
        checklist_args.update_region_cache = false;
    }
    let fast_checklists = fast_prior_checklists(fast_models_dir.as_deref(), &checklist_args);
    check_cancelled(cancel, "Reclassify")?;
    let override_count = existing_records
        .iter()
        .filter(|(dec, _)| dec.is_human_reviewed())
        .count();
    if override_count > 0 {
        println!(
            "[avicull] Fast reclassification will preserve {override_count} human-reviewed decision(s) (use --reclassify-mode forced-all to overwrite)."
        );
    }

    let embedding_map = load_embedding_map_readonly(db)?;
    check_cancelled(cancel, "Reclassify")?;
    let conf_mode: ConfidenceMode = args.confidence_mode.parse().map_err(|e| anyhow!("{e}"))?;
    emit_progress(
        progress,
        "reclassify-score",
        0,
        Some(total),
        "Scoring cached embeddings",
        false,
    );
    check_cancelled(cancel, "Reclassify")?;
    let updated_decisions = score_cached_reclassify(
        &existing_records,
        &embedding_map,
        &fast_checklists,
        args.geo_prior_weight,
        args.burst_window_ms,
        conf_mode,
        args.min_confidence,
    );
    emit_progress(
        progress,
        "reclassify-score",
        total,
        Some(total),
        "Scored cached embeddings",
        false,
    );
    check_cancelled(cancel, "Reclassify")?;

    if !args.dry_run {
        persist_reclassified_decisions(
            db,
            &existing_records,
            &embedding_map,
            &updated_decisions,
            progress,
            cancel,
        )?;
        check_cancelled(cancel, "Reclassify")?;

        let effective_mode = match db.get_latest_run_mode()? {
            Some(saved_mode) if args.mode == OrganizationMode::InPlace => saved_mode,
            _ => args.mode,
        };

        if effective_mode != OrganizationMode::InPlace {
            let bundles_by_id: std::collections::HashMap<&str, &AssetBundle> = existing_records
                .iter()
                .map(|(_, b)| (b.bundle_id.as_str(), b))
                .collect();
            let old_by_id: std::collections::HashMap<&str, &crate::BundleDecision> =
                existing_records
                    .iter()
                    .map(|(d, _)| (d.bundle_id.as_str(), d))
                    .collect();
            let sync_run_id = format!("reclassify_{}", chrono::Utc::now().timestamp_millis());
            emit_progress(
                progress,
                "reclassify-sync",
                0,
                Some(total),
                "Synchronizing changed bundles to disk",
                false,
            );
            for (idx, decision) in updated_decisions.iter().enumerate() {
                check_cancelled(cancel, "Reclassify sync")?;
                let changed = old_by_id
                    .get(decision.bundle_id.as_str())
                    .is_some_and(|old| {
                        old.routing_tier != decision.routing_tier
                            || old.classification != decision.classification
                    });
                if changed {
                    if let Some(bundle) = bundles_by_id.get(decision.bundle_id.as_str()) {
                        let _ = super::reclassify::sync_bundle_disk_state_after_reclassify(
                            effective_mode,
                            bundle,
                            decision,
                            operating_root,
                            db,
                            &sync_run_id,
                            args.dry_run,
                        )?;
                    }
                }
                emit_progress(
                    progress,
                    "reclassify-sync",
                    idx + 1,
                    Some(total),
                    "Synchronized bundle disk state",
                    false,
                );
            }
            check_cancelled(cancel, "Reclassify sync")?;
        }

        check_cancelled(cancel, "Catalog generation")?;
        maybe_migrate_legacy_previews(operating_root);

        // Regenerate catalog.html view
        let trip_name = args
            .input
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Avian Photos");
        emit_progress(
            progress,
            "catalog",
            0,
            Some(1),
            "Regenerating HTML catalog",
            false,
        );
        check_cancelled(cancel, "Catalog generation")?;
        crate::organizer::regenerate_catalog_from_manifest(
            db,
            operating_root,
            Some(trip_name),
            Some(effective_mode),
        )?;
        emit_progress(
            progress,
            "catalog",
            1,
            Some(1),
            "Regenerated HTML catalog",
            false,
        );
        check_cancelled(cancel, "Catalog generation")?;

        if let Ok(sig) = crate::scanner::probe::compute_directory_signature(&args.input) {
            let _ = db.set_directory_sync_state(".", &sig);
        }
    }

    let confirmed = updated_decisions
        .iter()
        .filter(|d| d.routing_tier == RoutingTier::ConfirmedSpecies)
        .count();
    let review = updated_decisions
        .iter()
        .filter(|d| d.routing_tier == RoutingTier::NeedsReview)
        .count();
    let no_bird = updated_decisions
        .iter()
        .filter(|d| d.routing_tier == RoutingTier::NoBirdDetected)
        .count();

    emit_progress(
        progress,
        "reclassify",
        total,
        Some(total),
        "Fast reclassification complete",
        false,
    );
    check_cancelled(cancel, "Reclassify")?;

    if args.dry_run {
        println!(
            "✓ Dry run complete (no changes written). Confirmed: {confirmed}, Needs Review: {review}, No Bird: {no_bird}."
        );
    } else {
        println!("✓ Done! Confirmed: {confirmed}, Needs Review: {review}, No Bird: {no_bird}.");
    }

    Ok(())
}

/// Auto-converts any legacy `.jpg` previews under `avicull_catalog_files/previews` or
/// `.avicull/previews` into 800px lossy WebP previews during `organize` / `reclassify`.
fn maybe_migrate_legacy_previews(operating_root: &Path) {
    for dir_name in [
        crate::catalog::CATALOG_FILES_DIR,
        crate::catalog::LEGACY_CATALOG_FILES_DIR,
    ] {
        let previews_dir = operating_root.join(dir_name).join("previews");
        if previews_dir.is_dir() {
            let stats = crate::catalog::migrate_legacy_jpg_previews(&previews_dir);
            if stats.converted > 0 || stats.skipped > 0 || stats.failed > 0 {
                println!(
                    "  Migrated legacy JPEG previews in '{}': {} converted, {} removed (already WebP), {} failed.",
                    previews_dir.display(),
                    stats.converted,
                    stats.skipped,
                    stats.failed
                );
            }
        }
    }
}

/// Loads the checklist map used by fast reclassification: embedded static lists
/// overlaid with any fresh dynamic region-cache files under `models_dir`.
///
/// When `args.update_region_cache` is set, each region present in the trip is
/// first refreshed via [`crate::classifier::ensure_region_checklist_outcome`]
/// (explicit coords from the gazetteer lookup in `args.location`, else `None`
/// coords which still allow the eBird/static legs). Failures degrade to the
/// static lists instead of aborting the re-score.
///
/// # Arguments
/// * `models_dir` - Resolved models directory containing `region_cache/`, if any.
/// * `args` - Organize arguments (`update_region_cache`, `no_prompt`).
///
/// # Returns
/// Region code → taxon-id sets (static ∪ fresh cache).
#[must_use]
pub fn fast_prior_checklists(
    models_dir: Option<&Path>,
    args: &OrganizeConfig,
) -> std::collections::HashMap<String, std::collections::HashSet<String>> {
    if args.update_region_cache {
        if let Some(dir) = models_dir {
            let engine =
                crate::location::gazetteer::GazetteerEngine::load_embedded().unwrap_or_default();
            let coord = args.location.as_deref().and_then(|loc| {
                crate::location::resolver::resolve_from_override(loc, &engine)
                    .map(|r| (r.latitude, r.longitude))
            });
            let (lat, lng) = coord.unwrap_or((0.0, 0.0));
            for region in crate::classifier::EMBEDDED_REGIONAL_CHECKLISTS.keys() {
                let _ = crate::classifier::ensure_region_checklist_outcome(
                    region,
                    lat,
                    lng,
                    dir,
                    true,
                    crate::classifier::REGION_CACHE_TTL_SECS,
                    None,
                );
            }
            println!(
                "[avicull] Region cache refresh requested; re-ranking stored posteriors under refreshed priors."
            );
        }
    }
    let mut checklists = crate::classifier::load_embedded_regional_checklists();
    if let Some(dir) = models_dir {
        let cache_dir = crate::classifier::region_cache_dir(dir);
        if let Ok(entries) = std::fs::read_dir(&cache_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|e| e != "json") {
                    continue;
                }
                if let Some(cached) = crate::classifier::load_cached_region(&path).filter(|c| {
                    c.source != crate::classifier::REGION_SOURCE_STATIC
                        && crate::classifier::is_region_cache_fresh_ensure_static(Some(c.clone()))
                }) {
                    checklists
                        .entry(cached.region_code)
                        .or_default()
                        .extend(cached.taxon_ids);
                }
            }
        }
    }
    checklists
}

/// Re-fuses stored visual probabilities with current regional priors (fast path).
///
/// For each prediction the stored `visual_prob` is multiplied by
/// `get_regional_prior_multiplier(region, taxon, category, checklists)`
/// raised to `geo_prior_weight`, then the top-5 set is renormalised to the
/// stored combined mass so score calibration (and therefore routing tiers
/// downstream in burst consensus) stays comparable to a fresh inference.
/// Bundles without a resolvable region keep their stored scores verbatim.
///
/// # Arguments
/// * `predictions` - Stored top-5 predictions (mutated in place).
/// * `bundle` - Bundle carrying `gps_coords`/`trip_folder_name` for region lookup.
/// * `checklists` - Static ∪ fresh-cache checklist map.
/// * `geo_weight` - Prior exponent $\alpha$ (`args.geo_prior_weight`).
pub fn apply_refreshed_prior_to_predictions(
    predictions: &mut [crate::types::SpeciesPrediction],
    bundle: &AssetBundle,
    checklists: &std::collections::HashMap<String, std::collections::HashSet<String>>,
    geo_weight: f32,
) {
    let region = bundle_region_code(bundle);
    let Some(region) = region else {
        return;
    };
    if !checklists.contains_key(&region) {
        return;
    }
    let stored_mass: f32 = predictions.iter().map(|p| p.combined_score).sum();
    let mut raw: Vec<f32> = Vec::with_capacity(predictions.len());
    for pred in predictions.iter_mut() {
        let category = pred.category();
        let mult = crate::classifier::get_regional_prior_multiplier(
            Some(&region),
            &pred.taxon_id,
            &category,
            checklists,
        );
        pred.geo_prior = mult;
        let factor = if geo_weight.abs() < f32::EPSILON {
            1.0
        } else {
            mult.powf(geo_weight)
        };
        let score = pred.visual_prob * factor;
        pred.combined_score = score;
        raw.push(score);
    }
    let raw_sum: f32 = raw.iter().sum();
    if raw_sum > 1e-12 && stored_mass > 1e-12 {
        let scale = stored_mass / raw_sum;
        for pred in predictions.iter_mut() {
            pred.combined_score *= scale;
        }
    }
}

/// Resolves a bundle's checklist region code from its persisted location
/// (EXIF/gazetteer coords via nearest gazetteer entry, else trip folder name).
///
/// # Arguments
/// * `bundle` - Bundle whose region code is needed.
///
/// # Returns
/// `Some(region_code)` such as `"IN-RJ"`, or `None` when unresolvable.
#[must_use]
pub fn bundle_region_code(bundle: &AssetBundle) -> Option<String> {
    if let Some(name) = bundle.resolved_location_name.as_deref() {
        if let Ok(engine) = crate::location::gazetteer::GazetteerEngine::get_embedded() {
            if let Some(matches) = engine.search(name, 1).first() {
                if !matches.0.region_code.is_empty() {
                    return Some(matches.0.region_code.clone());
                }
            }
        }
    }
    if let Some(coords) = bundle.gps_coords {
        if let Ok(engine) = crate::location::gazetteer::GazetteerEngine::get_embedded() {
            if let Some((entry, _)) =
                engine.find_nearest(coords.latitude, coords.longitude, Some(300.0))
            {
                if !entry.region_code.is_empty() {
                    return Some(entry.region_code.clone());
                }
            }
        }
    }
    None
}
