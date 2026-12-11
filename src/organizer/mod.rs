//! # Hierarchy Organization, APFS Hard Links & Name Formatting
//!
//! Handles destination tree generation via POSIX hard links:
//! - Materializes zero-byte links pointing to original source inodes (`st_ino`).
//! - Encodes trip, capture date, location, and confidence into descriptive filenames.
//! - Converts species common names into cross-platform filesystem slugs.
//! - Routes assets into `Species_Slug/`, `_Needs_Review/Species_Slug/`, or `_No_Bird_Detected/`.

pub mod batch;
pub mod chunk;
pub mod correct;
pub mod engine;
pub mod inplace;
pub mod reconcile;
pub use crate::catalog::DEFAULT_CATALOG_FILENAME;
pub use batch::*;
pub use chunk::*;
pub use correct::*;
pub use engine::*;
pub use inplace::*;
pub use reconcile::*;

use crate::catalog::CatalogItem;
use crate::db::{HardlinkOperation, ManifestDb};
use crate::scanner::decompose_filename;
use crate::storage::{StorageBackend, StorageKind};
use crate::types::{
    AssetBundle, AssetCategory, AvicullError, BundleDecision, OrganizationMode, RoutingTier,
};
use anyhow::{Context, Result};
use chrono::Utc;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Validates that the requested organization mode is supported by the storage backend.
/// Rejects `--mode hierarchy` on non-local storage backends (CloudStorage / NetworkShare).
pub fn validate_organization_mode_for_backend(
    backend: &dyn StorageBackend,
    mode: OrganizationMode,
) -> Result<()> {
    if mode == OrganizationMode::HierarchicalHardlinkHierarchy
        && backend.kind() != StorageKind::LocalVolume
    {
        let storage_desc = match backend.kind() {
            StorageKind::MacOSCloudStorage => "cloud-synchronized storage",
            StorageKind::NetworkShare => "network shares (SMB/NFS)",
            StorageKind::LocalVolume => "local storage",
        };
        return Err(AvicullError::HierarchyModeUnsupportedOnRemote {
            storage_type: storage_desc,
        }
        .into());
    }
    Ok(())
}

/// Sanitizes species common names into directory slugs:
/// Replaces spaces with underscores, strips apostrophes, and replaces non-alphanumerics
/// (except '-' and '_') with '_'.
pub fn sanitize_species_slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c == '\'' {
            // Strip apostrophes
            continue;
        }
        if c == ' ' {
            out.push('_');
        } else if c.is_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('-');
    trimmed.to_string()
}

/// Constructs formatted destination filename:
/// `<TripPrefix__><OriginalStem>_<Date>_<Location>_<Confidence:0.2>.<OriginalExt>`
/// Preserves compound sidecar extensions (e.g. `DSC_4011.JPG.xmp` -> `DSC_4011_2025-01-26_Saul_Kere_0.96.JPG.xmp`).
pub fn format_destination_filename(
    original_filename: &str,
    confidence: f32,
    trip_prefix: Option<&str>,
    capture_date: Option<&str>,
    inferred_location: Option<&str>,
) -> String {
    let conf_str = format!("{confidence:.2}");

    let (stem, remainder) = if let Some((base_stem, _)) = decompose_filename(original_filename) {
        // Find remainder after base_stem
        let rem = if original_filename.len() >= base_stem.len() {
            &original_filename[base_stem.len()..]
        } else {
            ""
        };
        (base_stem, rem.to_string())
    } else {
        // Fallback: split on first dot
        if let Some(pos) = original_filename.find('.') {
            (
                original_filename[..pos].to_string(),
                original_filename[pos..].to_string(),
            )
        } else {
            (original_filename.to_string(), String::new())
        }
    };

    let mut tags = Vec::new();
    if let Some(d) = capture_date {
        let trimmed = d.trim();
        if !trimmed.is_empty() {
            tags.push(trimmed);
        }
    }
    if let Some(loc) = inferred_location {
        let trimmed = loc.trim_matches(|c: char| c.is_whitespace() || c == '_');
        if !trimmed.is_empty() {
            tags.push(trimmed);
        }
    }

    let base_stem_with_tags = if tags.is_empty() {
        format!("{stem}_{conf_str}")
    } else {
        let tags_str = tags.join("_");
        format!("{stem}_{tags_str}_{conf_str}")
    };

    let filename = format!("{base_stem_with_tags}{remainder}");

    if let Some(prefix) = trip_prefix {
        format!("{prefix}__{filename}")
    } else {
        filename
    }
}

/// Constructs the destination directory path for an asset in hierarchy mode.
///
/// Hierarchy paths follow the singular multi-taxa schema:
/// - [`RoutingTier::ConfirmedSpecies`] -> `<output_root>/<Category>/<SubjectSlug>`
/// - [`RoutingTier::NeedsReview`] -> `<output_root>/_Needs_Review/<SubjectSlug>`
/// - [`RoutingTier::NoBirdDetected`] (or [`RoutingTier::NoSubjectDetected`]) -> `<output_root>/_No_Subject_Detected`
///
/// # Arguments
/// * `output_root` - Root hierarchy directory (e.g. `birds_hierarchy`).
/// * `category` - Singular taxonomic or genre category (e.g. `"Bird"`, `"Mammalia"`).
/// * `subject_slug` - Sanitized subject or species directory slug (e.g. `"White_throated_Kingfisher"`).
/// * `routing_tier` - Destination sorting tier ([`RoutingTier`]).
///
/// # Returns
/// A [`PathBuf`] pointing to the target directory.
#[must_use]
pub fn build_output_destination_path(
    output_root: &Path,
    category: &str,
    subject_slug: &str,
    routing_tier: RoutingTier,
) -> PathBuf {
    let cat = if category.trim().is_empty() {
        "Bird"
    } else {
        category.trim()
    };
    let clean_slug = subject_slug.trim();
    let effective_subject = if let Some(stripped) = clean_slug.strip_prefix(&format!("{cat}_")) {
        stripped
    } else if let Some(stripped) = clean_slug.strip_prefix(&format!("{cat}/")) {
        stripped
    } else if clean_slug.eq_ignore_ascii_case(cat) {
        ""
    } else {
        clean_slug
    };

    match routing_tier {
        RoutingTier::ConfirmedSpecies => {
            if effective_subject.is_empty() {
                output_root.join(cat)
            } else {
                output_root.join(cat).join(effective_subject)
            }
        }
        RoutingTier::NeedsReview => {
            if effective_subject.is_empty() {
                output_root.join(RoutingTier::DIR_NEEDS_REVIEW)
            } else {
                output_root
                    .join(RoutingTier::DIR_NEEDS_REVIEW)
                    .join(effective_subject)
            }
        }
        RoutingTier::NoBirdDetected => output_root.join(RoutingTier::DIR_NO_SUBJECT_DETECTED),
    }
}

/// Matches a species or subject slug against known multi-taxa categories.
#[must_use]
pub fn lookup_curated_category(slug: &str) -> Option<AssetCategory> {
    let cat = AssetCategory::from_slug(slug);
    if cat == AssetCategory::Bird {
        None
    } else {
        Some(cat)
    }
}

/// Resolves the taxonomic or photographic category from a bundle decision.
///
/// # Arguments
/// * `decision` - Classification decision for an asset bundle.
///
/// # Returns
/// The resolved [`AssetCategory`], returning [`AssetCategory::NoSubjectDetected`]
/// if the subject cannot be identified or classified.
#[must_use]
pub fn resolve_category_for_decision(decision: &BundleDecision) -> AssetCategory {
    if decision.routing_tier == crate::types::RoutingTier::NoBirdDetected {
        return AssetCategory::NoSubjectDetected;
    }

    if decision.category() != &AssetCategory::NoSubjectDetected {
        return decision.category().clone();
    }

    let from_slug = AssetCategory::from_slug(decision.assigned_species_slug());
    if from_slug != AssetCategory::NoSubjectDetected {
        return from_slug;
    }

    if let Some(top) = decision.top_predictions.first() {
        let from_pred = top.category();
        if from_pred != AssetCategory::NoSubjectDetected {
            return from_pred;
        }
        let from_taxon_id = AssetCategory::from_slug(&top.taxon_id);
        if from_taxon_id != AssetCategory::NoSubjectDetected {
            return from_taxon_id;
        }
        let from_common = AssetCategory::from_slug(&top.common_name);
        if from_common != AssetCategory::NoSubjectDetected {
            return from_common;
        }
    }

    AssetCategory::NoSubjectDetected
}

/// Computes the target destination directory inside output_root based on routing tier and category.
#[must_use]
pub fn compute_target_dir(output_root: &Path, decision: &BundleDecision) -> PathBuf {
    let category = resolve_category_for_decision(decision);
    compute_target_dir_with_category(output_root, category.as_str(), decision)
}

/// Computes the target destination directory inside output_root given an explicit category and decision.
#[must_use]
pub fn compute_target_dir_with_category(
    output_root: &Path,
    category: &str,
    decision: &BundleDecision,
) -> PathBuf {
    build_output_destination_path(
        output_root,
        category,
        decision.assigned_species_slug(),
        decision.routing_tier,
    )
}

/// Materializes POSIX hard links for an AssetBundle and its companion and sidecar files.
/// Resolves collisions deterministically and handles re-run idempotency.
///
/// # Arguments
/// * `bundle` - Source asset bundle.
/// * `decision` - Classification decision.
/// * `output_root` - Root hierarchy directory.
/// * `run_id` - Current run identifier.
/// * `dry_run` - If true, plans hardlinks without modifying disk.
///
/// # Returns
/// A vector of [`HardlinkOperation`] records.
///
/// # Errors
/// Returns an error if filesystem directory creation or linking fails.
pub fn materialize_bundle_hardlinks(
    bundle: &AssetBundle,
    decision: &BundleDecision,
    output_root: &Path,
    run_id: &str,
    dry_run: bool,
) -> Result<Vec<HardlinkOperation>> {
    let category = resolve_category_for_decision(decision);
    materialize_bundle_hardlinks_with_category(
        bundle,
        decision,
        category.as_str(),
        output_root,
        run_id,
        dry_run,
    )
}

/// Materializes POSIX hard links for an AssetBundle with an explicit taxonomic category.
///
/// # Arguments
/// * `bundle` - Source asset bundle.
/// * `decision` - Classification decision.
/// * `category` - Singular taxonomic or genre category.
/// * `output_root` - Root hierarchy directory.
/// * `run_id` - Current run identifier.
/// * `dry_run` - If true, plans hardlinks without modifying disk.
///
/// # Returns
/// A vector of [`HardlinkOperation`] records.
///
/// # Errors
/// Returns an error if filesystem directory creation or linking fails.
pub fn materialize_bundle_hardlinks_with_category(
    bundle: &AssetBundle,
    decision: &BundleDecision,
    category: &str,
    output_root: &Path,
    run_id: &str,
    dry_run: bool,
) -> Result<Vec<HardlinkOperation>> {
    let target_dir = compute_target_dir_with_category(output_root, category, decision);

    if !dry_run {
        if !target_dir.exists() {
            fs::create_dir_all(&target_dir)
                .with_context(|| format!("Failed to create directory: {}", target_dir.display()))?;
        }
        // Backward compatibility: symlink _No_Bird_Detected -> _No_Subject_Detected
        if decision.routing_tier == RoutingTier::NoBirdDetected {
            let legacy_symlink = output_root.join(RoutingTier::DIR_NO_BIRD_DETECTED);
            if !legacy_symlink.exists() && fs::symlink_metadata(&legacy_symlink).is_err() {
                let _ = std::os::unix::fs::symlink(
                    RoutingTier::DIR_NO_SUBJECT_DETECTED,
                    &legacy_symlink,
                );
            }
        }
    }

    // Collect all files in bundle (primary + companions + sidecars)
    let mut files_to_link = Vec::new();
    files_to_link.push(bundle.primary_image.clone());
    for comp in &bundle.companion_images {
        files_to_link.push(comp.clone());
    }
    for sidecar in &bundle.sidecar_files {
        files_to_link.push(sidecar.clone());
    }

    let capture_date = bundle.capture_timestamp_ms.and_then(|ms| {
        chrono::DateTime::from_timestamp_millis(ms).map(|dt| dt.format("%Y-%m-%d").to_string())
    });

    let inferred_location = bundle
        .resolved_location_name
        .as_deref()
        .map(sanitize_species_slug);

    // First check if primary file has a collision requiring trip prefix
    let primary_filename = bundle.primary_image.file_name().map_or_else(
        || "image.jpg".to_string(),
        |f| f.to_string_lossy().to_string(),
    );

    let normal_dst_filename = format_destination_filename(
        &primary_filename,
        decision.final_confidence,
        None,
        capture_date.as_deref(),
        inferred_location.as_deref(),
    );
    let normal_dst_path = target_dir.join(&normal_dst_filename);

    let needs_trip_prefix = if normal_dst_path.exists() {
        if let Ok(meta) = fs::metadata(&normal_dst_path) {
            meta.ino() != bundle.source_inode
        } else {
            false
        }
    } else {
        false
    };

    let trip_slug = if needs_trip_prefix {
        Some(sanitize_species_slug(&bundle.trip_folder_name))
    } else {
        None
    };

    let mut operations = Vec::new();
    let now = Utc::now().to_rfc3339();

    for src_path in files_to_link {
        let src_filename = src_path
            .file_name()
            .map_or_else(|| "file".to_string(), |f| f.to_string_lossy().to_string());

        let dst_filename = format_destination_filename(
            &src_filename,
            decision.final_confidence,
            trip_slug.as_deref(),
            capture_date.as_deref(),
            inferred_location.as_deref(),
        );

        let mut dst_path = target_dir.join(dst_filename);
        let src_meta = fs::metadata(&src_path)
            .with_context(|| format!("Failed to stat source file: {}", src_path.display()))?;
        let src_ino = src_meta.ino();

        let mut status = "planned".to_string();
        let mut counter = 1;

        let base_stem = dst_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        let base_ext = dst_path
            .extension()
            .and_then(|e| e.to_str())
            .map(std::string::ToString::to_string);

        while dst_path.exists() {
            if let Ok(dst_meta) = fs::metadata(&dst_path) {
                if dst_meta.ino() == src_ino {
                    status = "already_linked".to_string();
                    break;
                }
                // Different file with same name: append clean numbered counter from base
                let new_name = match &base_ext {
                    Some(e) => format!("{base_stem}_{counter}.{e}"),
                    None => format!("{base_stem}_{counter}"),
                };
                dst_path = target_dir.join(new_name);
                counter += 1;
            } else {
                break;
            }
        }

        if !dry_run && status != "already_linked" {
            // Create hard link
            fs::hard_link(&src_path, &dst_path).with_context(|| {
                format!(
                    "Failed to create hard link from '{}' to '{}'",
                    src_path.display(),
                    dst_path.display()
                )
            })?;
            status = "linked".to_string();
        }

        operations.push(HardlinkOperation {
            op_id: None,
            run_id: run_id.to_string(),
            bundle_id: bundle.bundle_id.clone(),
            source_path: src_path,
            dest_path: dst_path,
            source_inode: src_ino,
            status,
            operation_type: "hardlink".to_string(),
            executed_at: Some(now.clone()),
        });
    }

    Ok(operations)
}

/// Unlinks generated hard links or rolls back in-place renames for a given run ID,
/// leaving input files completely untouched and restoring original filenames.
pub fn clean_run_operations(db: &ManifestDb, run_id: &str) -> Result<usize> {
    let ops = db.get_run_operations(run_id)?;
    let mut cleaned_count = 0usize;
    let mut affected_dirs = Vec::new();

    // Process operations in reverse order
    for op in ops.into_iter().rev() {
        if op.operation_type == "in_place_rename" {
            if op.status == "renamed" {
                if op.dest_path == op.source_path {
                    continue;
                }
                if op.dest_path.exists() {
                    fs::rename(&op.dest_path, &op.source_path).with_context(|| {
                        format!(
                            "Failed to revert rename '{}' -> '{}'",
                            op.dest_path.display(),
                            op.source_path.display()
                        )
                    })?;
                    cleaned_count += 1;
                }
                if let Some(id) = op.op_id {
                    let _ = db.update_operation_status(id, "reverted");
                }
            }
        } else {
            // Hardlink operation
            if op.status == "linked" || op.status == "already_linked" {
                // Defense-in-depth safety checks:
                // 1. Never unlink if destination path equals source path
                if op.dest_path == op.source_path {
                    continue;
                }
                if op.dest_path.exists() {
                    // Safety check: ensure destination inode matches source inode
                    if let Ok(meta) = fs::metadata(&op.dest_path) {
                        if meta.ino() == op.source_inode {
                            fs::remove_file(&op.dest_path).with_context(|| {
                                format!("Failed to unlink '{}'", op.dest_path.display())
                            })?;
                            cleaned_count += 1;
                            if let Some(parent) = op.dest_path.parent() {
                                affected_dirs.push(parent.to_path_buf());
                                if let Some(grandparent) = parent.parent() {
                                    affected_dirs.push(grandparent.to_path_buf());
                                }
                            }
                        }
                    }
                }
                if let Some(id) = op.op_id {
                    let _ = db.update_operation_status(id, "unlinked");
                }
            }
        }
    }

    // Clean up empty directories: sort descending by path component depth
    // so children directories are removed before parent directories
    affected_dirs.sort_by_key(|b| std::cmp::Reverse(b.components().count()));
    affected_dirs.dedup();
    for d in affected_dirs {
        if d.exists() {
            let _ = fs::remove_dir(&d);
        }
        if let Some(parent) = d.parent() {
            let legacy_symlink = parent.join(RoutingTier::DIR_NO_BIRD_DETECTED);
            if fs::symlink_metadata(&legacy_symlink).is_ok() && !legacy_symlink.exists() {
                let _ = fs::remove_file(&legacy_symlink);
            }
        }
    }

    Ok(cleaned_count)
}

/// Unlinks all generated hard links in output directory for a given run ID,
/// leaving input files completely untouched. Also safely rolls back any in-place renames.
pub fn clean_run_hardlinks(db: &ManifestDb, run_id: &str) -> Result<usize> {
    clean_run_operations(db, run_id)
}

/// Outcome of materializing a chunk of bundles with retry resilience.
#[derive(Debug, Clone)]
pub struct ChunkMaterializationOutcome {
    pub successful_bundles: Vec<AssetBundle>,
    pub failed_bundle_ids: Vec<String>,
    pub was_dataless_flags: Vec<bool>,
    pub space_saved_bytes: u64,
}

/// Materializes a slice of bundles with retry and backoff on transient errors.
///
/// On transient errors, retries once after `retry_backoff`.
/// If the second attempt fails, records the bundle as `pending_download_failed`
/// in SQLite and excludes it from `successful_bundles`.
pub fn materialize_chunk_with_retry(
    bundles: &[AssetBundle],
    backend: &dyn StorageBackend,
    db: &ManifestDb,
    run_id: &str,
    retry_backoff: std::time::Duration,
) -> ChunkMaterializationOutcome {
    let mut successful_bundles = Vec::new();
    let mut failed_bundle_ids = Vec::new();
    let mut was_dataless_flags = Vec::new();
    let mut space_saved_bytes = 0u64;

    for bundle in bundles {
        let loc = backend.inspect_locality(&bundle.primary_image).unwrap_or(
            crate::storage::FileLocality {
                is_dataless: false,
                pre_existing_local: true,
                file_size_bytes: 0,
            },
        );

        let mut mat_res = backend.materialize(&bundle.primary_image);
        if mat_res.is_err() {
            // Retry once after backoff
            if !retry_backoff.is_zero() {
                std::thread::sleep(retry_backoff);
            }
            mat_res = backend.materialize(&bundle.primary_image);
        }

        match mat_res {
            Ok(_) => {
                if loc.is_dataless {
                    space_saved_bytes += loc.file_size_bytes;
                }
                successful_bundles.push(bundle.clone());
                was_dataless_flags.push(loc.is_dataless);
            }
            Err(e) => {
                let err_msg = format!("{e}");
                eprintln!(
                    "Warning: Failed to materialize asset '{}': {}. Marking as pending retry.",
                    bundle.primary_image.display(),
                    err_msg
                );
                let _ = db.record_pending_download_failure(run_id, bundle, &err_msg);
                failed_bundle_ids.push(bundle.bundle_id.clone());
            }
        }
    }

    ChunkMaterializationOutcome {
        successful_bundles,
        failed_bundle_ids,
        was_dataless_flags,
        space_saved_bytes,
    }
}

/// Reverts all in-place renames for a given run ID.
pub fn clean_run_inplace(db: &ManifestDb, run_id: &str) -> Result<usize> {
    db.rollback_inplace_renames(run_id)
}

/// Determines whether an existing cached photo bundle should be re-evaluated and reclassified.
///
/// # Invariants & Reclassification Precedence
/// 1. **Explicit `--reclassify` Opt-In**:
///    If `force_reclassify` is `true`, all photo bundles across the archive are queued for
///    re-detection and re-classification from scratch (doing the entire thing again).
/// 2. **User Overrides Preserved on Normal Organize**:
///    If `existing_decision.is_user_override` is `true` and `force_reclassify` is `false`, this
///    function returns `false`. Explicit human corrections recorded via `avicull correct` or the
///    HTML catalog are strictly preserved during incremental `organize` re-runs.
/// 3. **Spatial & Coordinate Prior Updates**:
///    If `bundle.gps_coords != old_bundle.gps_coords`, the bundle's geographic location has changed
///    (e.g. from newly assigned EXIF, parent directory gazetteer resolution, or catalog override),
///    requiring Bayesian spatial-temporal prior re-evaluation (`true`).
/// 4. **Idempotent Retention**:
///    Bundles with existing valid classifications and identical coordinates return `false`.
///
/// # Arguments
/// * `bundle` - The currently discovered asset bundle with up-to-date resolved coordinates.
/// * `existing_decision` - The previously recorded decision from the SQLite manifest.
/// * `old_bundle` - The cached asset bundle metadata from the SQLite manifest.
/// * `force_reclassify` - Whether the user supplied `--reclassify`.
///
/// # Returns
/// `true` if the bundle requires re-classification; `false` if the cached decision should be reused.
#[must_use]
pub fn should_reclassify_bundle(
    bundle: &AssetBundle,
    existing_decision: &BundleDecision,
    old_bundle: &AssetBundle,
    force_reclassify: bool,
) -> bool {
    if force_reclassify {
        return true;
    }
    if existing_decision.is_human_reviewed() {
        return false;
    }
    if bundle.gps_coords != old_bundle.gps_coords {
        return true;
    }
    false
}

/// Regenerates `catalog.html` directly from the SQLite manifest database.
///
/// # Arguments
/// * `db` - Open `ManifestDb` instance containing bundle decisions and records.
/// * `operating_root` - Root directory where `catalog.html` will be placed.
/// * `trip_name` - Optional display name for the trip header in the catalog.
/// * `mode` - Organization mode; if `None`, looks up the latest run mode from `db`.
///
/// # Returns
/// The destination path of the generated HTML catalog.
///
/// # Errors
/// Returns `Err` if SQLite read operations or catalog HTML emission fail.
pub fn regenerate_catalog_from_manifest(
    db: &ManifestDb,
    operating_root: &Path,
    trip_name: Option<&str>,
    mode: Option<OrganizationMode>,
) -> Result<PathBuf> {
    let catalog_path = operating_root.join(crate::catalog::DEFAULT_CATALOG_FILENAME);
    regenerate_catalog_from_manifest_ext(
        db,
        operating_root,
        &catalog_path,
        trip_name,
        mode,
        crate::catalog::ThumbnailEmbeddingPolicy::Auto,
    )
}

/// Checks whether `path` is already relative or resides under `operating_root` (or `canonical_root`).
///
/// # Arguments
/// * `path` - Filesystem path to inspect.
/// * `operating_root` - Active archive or hierarchy root directory.
/// * `canonical_root` - Optional canonicalized `operating_root` for symlink-aware prefix checks.
///
/// # Returns
/// `true` if `path` is relative or prefixed by `operating_root` / `canonical_root`.
pub(crate) fn is_path_under_root(
    path: &Path,
    operating_root: &Path,
    canonical_root: Option<&Path>,
) -> bool {
    path.is_relative()
        || path.starts_with(operating_root)
        || canonical_root.is_some_and(|cr| path.starts_with(cr))
}

fn resolve_rebased_primary_path(bundle: &AssetBundle, target_root: &Path) -> Option<PathBuf> {
    if let Some(ref rel) = bundle.relative_path {
        let joined = target_root.join(rel);
        return match bundle.primary_image.file_name() {
            Some(fname) if rel.file_name() != Some(fname) => Some(joined.with_file_name(fname)),
            _ => Some(joined),
        };
    }

    let fname = bundle.primary_image.file_name()?;
    let direct = target_root.join(fname);
    if direct.exists() {
        return Some(direct);
    }
    let under_trip = target_root.join(&bundle.trip_folder_name).join(fname);
    if under_trip.exists() {
        return Some(under_trip);
    }
    None
}

/// Rebases an [`AssetBundle`]'s source file paths onto `operating_root` using `relative_path`
/// when stored manifest paths belong to a moved or copied directory tree.
///
/// # Arguments
/// * `bundle` - Asset bundle whose primary, companion, and sidecar paths will be rebased in memory.
/// * `operating_root` - Active archive root directory.
/// * `canonical_root` - Optional canonicalized `operating_root`.
pub(crate) fn rebase_bundle_to_operating_root(
    bundle: &mut AssetBundle,
    operating_root: &Path,
    canonical_root: Option<&Path>,
) {
    if is_path_under_root(&bundle.primary_image, operating_root, canonical_root) {
        return;
    }

    let target_root = canonical_root.unwrap_or(operating_root);
    let Some(rebased_primary) = resolve_rebased_primary_path(bundle, target_root) else {
        return;
    };

    let rebased_dir = rebased_primary.parent().map(Path::to_path_buf);
    bundle.primary_image = rebased_primary;

    let Some(dir) = rebased_dir else {
        return;
    };
    for path in bundle
        .companion_images
        .iter_mut()
        .chain(bundle.sidecar_files.iter_mut())
    {
        if !is_path_under_root(path, operating_root, canonical_root) {
            if let Some(fname) = path.file_name() {
                *path = dir.join(fname);
            }
        }
    }
}

fn is_hierarchy_bucket_dir(name: &str) -> bool {
    matches!(
        name,
        "Bird"
            | "Mammalia"
            | "Insecta"
            | "Reptilia"
            | "Amphibia"
            | "Scenery"
            | "Architecture"
            | "Portrait"
            | "Abstract"
            | RoutingTier::DIR_NEEDS_REVIEW
            | RoutingTier::DIR_NO_SUBJECT_DETECTED
            | RoutingTier::DIR_NO_BIRD_DETECTED
    )
}

fn extract_hierarchy_tail_relative(dest: &Path) -> Option<PathBuf> {
    let comps: Vec<_> = dest.components().collect();
    for (idx, comp) in comps.iter().enumerate() {
        if let Some(name) = comp.as_os_str().to_str() {
            if is_hierarchy_bucket_dir(name) {
                return Some(comps[idx..].iter().collect());
            }
            if name == "birds_hierarchy" && idx + 1 < comps.len() {
                return Some(comps[idx + 1..].iter().collect());
            }
        }
    }
    None
}

/// Resolves a stored hierarchy destination path's bucket-relative tail (`Category/Species/file`,
/// `_Needs_Review/...`, `_No_Subject_Detected/...`, or custom `Other(...)` bucket) beneath `root`
/// when it exists on disk.
///
/// # Arguments
/// * `dest` - Stored hierarchy destination path from `hardlink_operations`.
/// * `root` - Active `birds_hierarchy` root directory.
///
/// # Returns
/// `Some(PathBuf)` pointing to the existing rebased file beneath `root`, or `None`.
pub(crate) fn resolve_hierarchy_tail_under_root(dest: &Path, root: &Path) -> Option<PathBuf> {
    if let Some(tail) = extract_hierarchy_tail_relative(dest) {
        let candidate = root.join(tail);
        if candidate.exists() {
            return Some(candidate);
        }
    }

    let comps: Vec<_> = dest.components().collect();
    for tail_len in [3usize, 2usize] {
        if comps.len() >= tail_len {
            let tail: PathBuf = comps[comps.len() - tail_len..].iter().collect();
            let candidate = root.join(tail);
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Resolves a hierarchy-mode hardlink destination path under `operating_root`, rebasing
/// stored operation paths when the `birds_hierarchy` directory has been moved or copied.
///
/// # Arguments
/// * `ops` - Recorded operations for the bundle.
/// * `source_file` - Original source file path from the bundle.
/// * `operating_root` - Active hierarchy root directory.
/// * `canonical_root` - Optional canonicalized `operating_root`.
/// * `decision` - Classification decision for computing the expected destination directory.
///
/// # Returns
/// `Some(PathBuf)` under `operating_root` when resolved or rebased, or `None`.
pub(crate) fn resolve_rebased_hierarchy_dest(
    ops: &[HardlinkOperation],
    source_file: &Path,
    operating_root: &Path,
    canonical_root: Option<&Path>,
    decision: &BundleDecision,
) -> Option<PathBuf> {
    let eff_root = canonical_root.unwrap_or(operating_root);
    let expected_dir = compute_target_dir(eff_root, decision);

    let matched_op = ops.iter().find(|op| {
        op.operation_type == "hardlink"
            && (op.source_path == source_file
                || source_file
                    .file_name()
                    .is_some_and(|f| op.source_path.file_name() == Some(f)))
    });

    if let Some(op) = matched_op {
        if is_path_under_root(&op.dest_path, operating_root, canonical_root)
            && op.dest_path.exists()
        {
            return Some(op.dest_path.clone());
        }

        if let Some(fname) = op.dest_path.file_name() {
            let expected_candidate = expected_dir.join(fname);
            if expected_candidate.exists() {
                return Some(expected_candidate);
            }
        }

        if let Some(tail_candidate) = resolve_hierarchy_tail_under_root(&op.dest_path, eff_root) {
            return Some(tail_candidate);
        }

        if is_path_under_root(&op.dest_path, operating_root, canonical_root) {
            return Some(op.dest_path.clone());
        }

        if let Some(tail) = extract_hierarchy_tail_relative(&op.dest_path) {
            return Some(eff_root.join(tail));
        }

        if let Some(fname) = op.dest_path.file_name() {
            return Some(expected_dir.join(fname));
        }
    }

    let fname = source_file.file_name()?;
    let fallback = expected_dir.join(fname);
    if fallback.exists() {
        Some(fallback)
    } else {
        None
    }
}

/// Resolves the current on-disk path for an `in-place-rename` file, rebasing destination
/// paths onto `rebased_dir` when the archive has been moved or copied.
///
/// # Arguments
/// * `initial` - Initial path prior to in-place renames.
/// * `ops` - Recorded operations for the bundle in chronological order.
/// * `operating_root` - Active archive root directory.
/// * `canonical_root` - Optional canonicalized `operating_root`.
/// * `rebased_dir` - Optional directory containing the rebased bundle files.
///
/// # Returns
/// The resolved on-disk [`PathBuf`] for the file.
pub(crate) fn resolve_rebased_inplace_file(
    initial: &Path,
    ops: &[HardlinkOperation],
    operating_root: &Path,
    canonical_root: Option<&Path>,
    rebased_dir: Option<&Path>,
) -> PathBuf {
    let mut best_existing = initial.to_path_buf();
    let mut chained_path = initial.to_path_buf();
    for op in ops {
        if op.operation_type != "in_place_rename" || op.status != "renamed" {
            continue;
        }
        let source_matches = op.source_path == initial
            || op.source_path == chained_path
            || chained_path
                .file_name()
                .is_some_and(|f| op.source_path.file_name() == Some(f));
        if !source_matches {
            continue;
        }

        chained_path.clone_from(&op.dest_path);

        if is_path_under_root(&op.dest_path, operating_root, canonical_root)
            && op.dest_path.exists()
        {
            best_existing.clone_from(&op.dest_path);
        } else if let (Some(dir), Some(fname)) = (rebased_dir, op.dest_path.file_name()) {
            let candidate = dir.join(fname);
            if candidate.exists() {
                best_existing = candidate;
            }
        }
    }
    best_existing
}

/// Resolves current primary, companion, and sidecar paths for an `in-place-rename` bundle,
/// rebasing stored operations onto `operating_root` when the archive has moved.
///
/// # Arguments
/// * `bundle` - Rebased asset bundle.
/// * `ops` - Recorded operations for `bundle.bundle_id`.
/// * `operating_root` - Active archive root directory.
/// * `canonical_root` - Optional canonicalized `operating_root`.
///
/// # Returns
/// Tuple of `(primary_path, companion_paths, sidecar_paths)`.
pub(crate) fn resolve_rebased_inplace_bundle_paths(
    bundle: &AssetBundle,
    ops: &[HardlinkOperation],
    operating_root: &Path,
    canonical_root: Option<&Path>,
) -> (PathBuf, Vec<PathBuf>, Vec<PathBuf>) {
    let rebased_dir = bundle.primary_image.parent();
    let map_file = |p: &Path| {
        resolve_rebased_inplace_file(p, ops, operating_root, canonical_root, rebased_dir)
    };
    let primary = map_file(&bundle.primary_image);
    let companions = bundle
        .companion_images
        .iter()
        .map(|p| map_file(p))
        .collect();
    let sidecars = bundle.sidecar_files.iter().map(|p| map_file(p)).collect();
    (primary, companions, sidecars)
}

/// Constructs a [`CatalogItem`] for a bundle and decision according to the active [`OrganizationMode`],
/// rebasing stored manifest and operation paths onto `operating_root`.
///
/// # Arguments
/// * `db` - Manifest database storing operations for the bundle.
/// * `bundle` - Asset bundle metadata from SQLite.
/// * `decision` - Classification decision for the bundle.
/// * `effective_mode` - Active organization mode.
/// * `operating_root` - Target root directory for resolving asset paths.
/// * `canonical_root` - Optional canonicalized `operating_root`.
///
/// # Returns
/// A [`CatalogItem`] with rebased on-disk paths.
pub(crate) fn build_catalog_item_for_mode(
    db: &ManifestDb,
    mut bundle: AssetBundle,
    decision: &BundleDecision,
    effective_mode: OrganizationMode,
    operating_root: &Path,
    canonical_root: Option<&Path>,
) -> CatalogItem {
    if effective_mode != OrganizationMode::HierarchicalHardlinkHierarchy {
        rebase_bundle_to_operating_root(&mut bundle, operating_root, canonical_root);
    }

    let (prim_dest, comp_dests, sidecar_dests) = match effective_mode {
        OrganizationMode::HierarchicalHardlinkHierarchy => {
            let ops = db
                .get_bundle_operations(&bundle.bundle_id)
                .unwrap_or_default();
            let resolve = |src: &Path| {
                resolve_rebased_hierarchy_dest(&ops, src, operating_root, canonical_root, decision)
            };
            let p_dest = resolve(&bundle.primary_image);
            let c_dests = bundle
                .companion_images
                .iter()
                .filter_map(|c| resolve(c))
                .collect();
            let sc_dests = bundle
                .sidecar_files
                .iter()
                .filter_map(|sc| resolve(sc))
                .collect();
            (p_dest, Some(c_dests), Some(sc_dests))
        }
        OrganizationMode::InPlace => (
            Some(bundle.primary_image.clone()),
            Some(bundle.companion_images.clone()),
            Some(bundle.sidecar_files.clone()),
        ),
        OrganizationMode::InPlaceRename => {
            let ops = db
                .get_bundle_operations(&bundle.bundle_id)
                .unwrap_or_default();
            let (primary, companions, sidecars) =
                resolve_rebased_inplace_bundle_paths(&bundle, &ops, operating_root, canonical_root);
            (Some(primary), Some(companions), Some(sidecars))
        }
    };

    CatalogItem::from_bundle_and_decision(&bundle, decision, prim_dest, comp_dests, sidecar_dests)
}

/// Regenerates an HTML catalog directly from the SQLite manifest database with an explicit destination path and thumbnail policy.
///
/// # Arguments
/// * `db` - Open `ManifestDb` instance containing bundle decisions and records.
/// * `operating_root` - Root directory where asset paths and preview links resolve.
/// * `catalog_path` - Exact destination path for the generated `catalog.html`.
/// * `trip_name` - Optional display name for the trip header in the catalog.
/// * `mode` - Organization mode; if `None`, looks up the latest run mode from `db`.
/// * `policy` - Policy governing thumbnail base64 embedding.
///
/// # Returns
/// The destination path of the generated HTML catalog.
///
/// # Errors
/// Returns `Err` if SQLite read operations or catalog HTML emission fail.
pub fn regenerate_catalog_from_manifest_ext(
    db: &ManifestDb,
    operating_root: &Path,
    catalog_path: &Path,
    trip_name: Option<&str>,
    mode: Option<OrganizationMode>,
    policy: crate::catalog::ThumbnailEmbeddingPolicy,
) -> Result<PathBuf> {
    let legacy = project_legacy_catalog(db, operating_root, trip_name, mode)?;
    crate::catalog::generate_html_catalog_with_policy(
        &legacy.trip_name,
        &legacy.items,
        legacy.mode,
        catalog_path,
        policy,
    )?;
    Ok(catalog_path.to_path_buf())
}

/// Catalog inputs projected from stored bundles: display title, per-bundle items, and the
/// organization mode the paths were projected for.
#[must_use]
pub struct LegacyCatalog {
    /// Display title shown in the catalog header.
    pub trip_name: String,
    /// Projected items, one per stored bundle.
    pub items: Vec<crate::catalog::CatalogItem>,
    /// Organization mode the paths were projected for.
    pub mode: OrganizationMode,
}

/// Projects stored bundles into catalog items, reading the manifest and location tables.
///
/// # Errors
/// Returns an error when the latest run mode or the manifest reads fail.
pub fn project_legacy_catalog(
    db: &ManifestDb,
    operating_root: &Path,
    trip_name: Option<&str>,
    mode: Option<OrganizationMode>,
) -> Result<LegacyCatalog> {
    let effective_mode = match mode {
        Some(m) => m,
        None => db
            .get_latest_run_mode()?
            .unwrap_or(OrganizationMode::InPlace),
    };

    let canonical_root = operating_root.canonicalize().ok();
    let fallback_trip_name = canonical_root
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .or_else(|| operating_root.file_name().and_then(|n| n.to_str()))
        .unwrap_or("Avian Photos");
    let effective_trip_name = trip_name.unwrap_or(fallback_trip_name);

    let all_db_bundles = db.get_all_bundles(None)?;
    let bundle_locs = db.get_all_bundle_locations().unwrap_or_default();
    let dir_locs = db.get_all_directory_locations().unwrap_or_default();
    let mut catalog_items = Vec::with_capacity(all_db_bundles.len());

    for (dec, mut b) in all_db_bundles {
        crate::location::resolver::apply_location_precedence_cached(
            &mut b,
            &bundle_locs,
            &dir_locs,
        );
        catalog_items.push(build_catalog_item_for_mode(
            db,
            b,
            &dec,
            effective_mode,
            operating_root,
            canonical_root.as_deref(),
        ));
    }

    Ok(LegacyCatalog {
        trip_name: effective_trip_name.to_string(),
        items: catalog_items,
        mode: effective_mode,
    })
}

/// Standalone runner for the `render-catalog` (alias `catalog`) command.
///
/// Directly reads predictions, decisions, and overrides from an existing `manifest.sqlite`
/// and generates or refreshes the HTML photo catalog without performing filesystem directory
/// scans or executing neural network inference.
///
/// # Arguments
/// * `args` - Standalone catalog rendering arguments specifying source, target output, and options.
///
/// # Returns
/// The absolute or relative destination path of the generated HTML catalog.
///
/// # Errors
/// Returns an error if the manifest database cannot be located or catalog emission fails.
pub fn render_catalog_standalone<'a>(
    args: impl Into<std::borrow::Cow<'a, crate::types::RenderCatalogConfig>>,
) -> Result<PathBuf> {
    let args = args.into();
    let args = args.as_ref();
    let db_path = if args.input.is_file() {
        args.input.clone()
    } else {
        let unhidden = args
            .input
            .join(crate::catalog::CATALOG_FILES_DIR)
            .join("manifest.sqlite");
        let legacy = args
            .input
            .join(crate::catalog::LEGACY_CATALOG_FILES_DIR)
            .join("manifest.sqlite");
        let direct = args.input.join("manifest.sqlite");
        if unhidden.exists() {
            unhidden
        } else if legacy.exists() {
            legacy
        } else if direct.exists() {
            direct
        } else {
            crate::catalog::resolve_manifest_db_path(None, None, Some(&args.input), args.mode)
        }
    };

    if !db_path.exists() {
        anyhow::bail!(
            "Manifest database not found at '{}'. Run 'avicull organize' first.",
            db_path.display()
        );
    }

    let db = ManifestDb::open(&db_path)?;

    let operating_root = if args.input.is_file() {
        crate::catalog::resolve_operating_root(&db_path)
    } else {
        args.input.clone()
    };

    let catalog_path = match &args.output_file {
        Some(custom) => custom.clone(),
        None => operating_root.join(DEFAULT_CATALOG_FILENAME),
    };

    let policy = if args.no_thumbnails {
        crate::catalog::ThumbnailEmbeddingPolicy::Suppressed
    } else {
        crate::catalog::ThumbnailEmbeddingPolicy::Auto
    };

    regenerate_catalog_from_manifest_ext(
        &db,
        &operating_root,
        &catalog_path,
        args.trip_name.as_deref(),
        args.mode,
        policy,
    )
}
