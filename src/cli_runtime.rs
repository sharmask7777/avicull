//! # CLI Command Execution Runtime
//!
//! Implements the behaviour behind every `avicull` subcommand except `mount`/`unmount`, which
//! own the process lifetime and stay in the binary entry point (`src/main.rs`), next to argument
//! parsing and the background update notice.
//!
//! ## Invariants
//!
//! Commands never write inside `--input` unless the resolved mode is `in-place-rename`; hierarchy
//! and in-place modes only create or remove links this tool recorded in the manifest.
//!
//! Keeping the command bodies in the library (rather than in the binary crate) makes them
//! reachable from in-process tests, so command output, manifest error paths, and relink logic are
//! measured by the coverage gate instead of being hidden behind subprocess spawns.

use crate::catalog::{resolve_manifest_db_path, resolve_operating_root};
use crate::cli::{
    CleanArgs, Commands, CompactPreviewsArgs, CorrectArgs, CreateMockDatasetArgs, HelpArgs,
    LocationArgs, ModelsArgs, ReclassifyArgs, RelinkArgs, RenderCatalogArgs, ReportArgs, ScanArgs,
    UpdateArgs,
};
use crate::db::ManifestDb;
use crate::geo::resolve_locations;
use crate::location::gazetteer::GazetteerEngine;
use crate::organizer::{clean_run_hardlinks, clean_run_operations, materialize_bundle_hardlinks};
use crate::scanner::{scan_input_tree_with_skip, validate_volume_and_disjointness};
use crate::types::{
    check_cancelled, emit_progress, AssetBundle, BundleDecision, CancelToken, OrganizationMode,
    ProgressSink, RoutingTier, DEFAULT_OUTPUT_DIR,
};
use anyhow::{anyhow, Result};
use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Label for a model-cache artifact that has not been downloaded yet.
const MISSING_ARTIFACT: &str = "Missing (run 'avicull models update' to install)";

/// Resolves `(operating_root, explicit_db_path)` for `reclassify`.
///
/// When `--db` is explicitly supplied, preserves that path instead of silently dropping it during
/// conversion into `OrganizeArgs`, deriving `operating_root` from the database location.
///
/// # Arguments
/// * `args` - Parsed `reclassify` subcommand arguments.
///
/// # Returns
/// A tuple `(operating_root, db_override)` where `db_override` is `Some(path)` iff `--db` was given.
#[must_use]
pub fn resolve_reclassify_paths(args: &ReclassifyArgs) -> (PathBuf, Option<PathBuf>) {
    if let Some(ref db_path) = args.db {
        return (resolve_operating_root(db_path), Some(db_path.clone()));
    }
    let mode = args.mode.unwrap_or(OrganizationMode::InPlace);
    let operating_root = if mode == OrganizationMode::HierarchicalHardlinkHierarchy {
        args.output
            .clone()
            .unwrap_or_else(|| args.input.join(DEFAULT_OUTPUT_DIR))
    } else {
        args.input.clone()
    };
    (operating_root, None)
}

/// Executes a parsed subcommand that does not require owning the process lifetime.
///
/// # Arguments
/// * `command` - The subcommand produced by `clap` argument parsing.
///
/// # Returns
/// `Ok(())` when the command completed successfully.
///
/// # Errors
/// Propagates manifest, filesystem, catalog, inference, and unknown-help-topic failures from the
/// underlying pipeline stages. `mount`/`unmount` are rejected because they own the process lifetime
/// and are handled directly by the binary entry point.
pub fn run_command(command: Commands) -> Result<()> {
    run_command_with_progress(command, None, None)
}

/// Executes a parsed subcommand with optional progress reporting and cooperative cancellation.
///
/// Threads `progress` and `cancel` through long-running handlers (`scan`, `relink`,
/// `compact-previews`, `models update`, `organize`, `reclassify`) while preserving identical
/// CLI behavior and stdout output when both options are `None`.
///
/// # Arguments
/// * `command` - The subcommand produced by `clap` argument parsing.
/// * `progress` - Optional callback sink receiving structured progress events.
/// * `cancel` - Optional cooperative cancellation token checked before long-running stages.
///
/// # Returns
/// `Ok(())` when the command completed successfully.
///
/// # Errors
/// Returns an error if cancelled or if the underlying command handler fails. `mount`/`unmount`
/// are rejected because they own the process lifetime and are handled by the binary entry point.
pub fn run_command_with_progress(
    command: Commands,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Command")?;
    match command {
        Commands::Scan(args) => run_scan(&args, progress, cancel),
        Commands::Organize(args) => {
            crate::organizer::run_organize_with_options(&args, None, progress, cancel)
        }
        Commands::Relink(args) => run_relink(&args, progress, cancel),
        Commands::Clean(args) => run_clean(&args, progress, cancel),
        Commands::Report(args) => run_report(&args, progress, cancel),
        Commands::Models(args) => run_models(&args, progress, cancel),
        Commands::Update(args) => run_update(&args, progress, cancel),
        Commands::Correct(args) => run_correct(&args, progress, cancel),
        Commands::Location(args) => run_location(args, progress, cancel),
        Commands::Help(args) => run_help(&args),
        Commands::CreateMockDataset(args) => run_create_mock_dataset(args),
        Commands::OrganizeAll(all_args) => {
            crate::organizer::batch::run_organize_all_with_progress(
                &all_args, progress, cancel,
            )
        }
        Commands::RenderCatalog(args) => run_render_catalog(&args, progress, cancel),
        Commands::CompactPreviews(args) => run_compact_previews(&args, progress, cancel),
        Commands::Reclassify(args) => {
            println!("== avicull reclassify ==");
            let (_operating_root, db_override) = resolve_reclassify_paths(&args);
            let organize_args: crate::cli::OrganizeArgs = args.into();
            crate::organizer::run_organize_with_options(
                &organize_args,
                db_override.as_deref(),
                progress,
                cancel,
            )
        }
        Commands::Mount(_) | Commands::Unmount(_) => Err(anyhow!(
            "'mount' and 'unmount' own the process lifetime and are dispatched by the binary entry point"
        )),
    }
}

/// Opens the manifest for a command that creates it when absent.
fn open_manifest(
    db: Option<&Path>,
    output: Option<&Path>,
    input: Option<&Path>,
    mode: Option<OrganizationMode>,
) -> Result<(PathBuf, ManifestDb)> {
    let db_path = resolve_manifest_db_path(db, output, input, mode);
    let manifest = ManifestDb::open_or_create(&db_path)?;
    Ok((db_path, manifest))
}

/// Opens the manifest for a command that fails when no previous run was recorded.
fn open_existing_manifest(
    db: Option<&Path>,
    output: Option<&Path>,
    input: Option<&Path>,
    mode: Option<OrganizationMode>,
) -> Result<(PathBuf, ManifestDb)> {
    let db_path = resolve_manifest_db_path(db, output, input, mode);
    if !db_path.exists() {
        return Err(anyhow!(
            "Manifest database not found at '{}'. Run 'avicull organize' first.",
            db_path.display()
        ));
    }
    open_manifest(Some(&db_path), None, None, None)
}

/// Resolves the run to operate on, defaulting to the most recent recorded run.
fn resolve_run_id<'a>(
    db: &ManifestDb,
    db_path: &Path,
    explicit: Option<&'a str>,
) -> Result<Cow<'a, str>> {
    if let Some(id) = explicit {
        return Ok(Cow::Borrowed(id));
    }
    let latest = run_id_or_error(db, db_path)?;
    Ok(Cow::Owned(latest))
}

/// Returns the most recent recorded run, or the manifest-path error when none exists.
fn run_id_or_error(db: &ManifestDb, db_path: &Path) -> Result<String> {
    db.get_latest_run_id()?.ok_or_else(|| {
        anyhow!(
            "No existing run found in manifest.sqlite at '{}'",
            db_path.display()
        )
    })
}

/// Audits an input tree without modifying it, reporting bundle and location coverage.
fn run_scan(
    args: &ScanArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Scan")?;
    println!("== avicull scan ==");
    let output_dir = match &args.output {
        Some(dir) => Cow::Borrowed(dir.as_path()),
        None => Cow::Owned(args.input.join(DEFAULT_OUTPUT_DIR)),
    };
    validate_volume_and_disjointness(&args.input, &output_dir)?;
    println!("✓ APFS same-volume and path validation succeeded.");
    emit_progress(
        progress,
        "scan",
        0,
        None,
        "Volume validation succeeded",
        false,
    );

    check_cancelled(cancel, "Scan")?;
    println!("Scanning source directory '{}'...", args.input.display());
    let mut bundles = scan_input_tree_with_skip(&args.input, Some(&output_dir))?;
    println!("✓ Discovered {} asset bundles.", bundles.len());
    emit_progress(
        progress,
        "scan",
        bundles.len(),
        Some(bundles.len()),
        format!("Discovered {} asset bundles", bundles.len()),
        false,
    );

    check_cancelled(cancel, "Scan")?;
    println!(
        "Resolving EXIF metadata and GPS coordinates across {} bundles...",
        bundles.len()
    );
    let def_coords = match (args.default_lat, args.default_lon) {
        (Some(la), Some(lo)) => Some((la, lo)),
        _ => None,
    };
    resolve_locations(&mut bundles, args.locations_file.as_deref(), def_coords)?;

    let with_gps = bundles.iter().filter(|b| b.gps_coords.is_some()).count();
    println!(
        "✓ Resolved GPS coordinates for {}/{} bundles.",
        with_gps,
        bundles.len()
    );

    let total_sidecars: usize = bundles.iter().map(|b| b.sidecar_files.len()).sum();
    let total_companions: usize = bundles.iter().map(|b| b.companion_images.len()).sum();
    println!(
        "✓ Associated {total_companions} companion images and {total_sidecars} sidecar files."
    );
    println!("Target output: {}", output_dir.display());
    println!("Ready for organize.");
    emit_progress(
        progress,
        "scan",
        bundles.len(),
        Some(bundles.len()),
        format!(
            "Scan complete: {} bundles ({with_gps} with GPS)",
            bundles.len()
        ),
        false,
    );
    Ok(())
}

/// Re-materializes hard links from cached predictions without rerunning inference.
fn run_relink(
    args: &RelinkArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Relink")?;
    println!("== avicull relink ==");
    let output_dir = args
        .io
        .output
        .clone()
        .or_else(|| args.io.input.as_ref().map(|p| p.join(DEFAULT_OUTPUT_DIR)))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_OUTPUT_DIR));
    let (db_path, db) = open_manifest(
        args.io.db.as_deref(),
        args.io.output.as_deref(),
        args.io.input.as_deref(),
        Some(OrganizationMode::HierarchicalHardlinkHierarchy),
    )?;
    let run_id = resolve_run_id(&db, &db_path, args.run_id.as_deref())?;

    println!(
        "Relinking run '{}' with min-confidence: {:.2}...",
        run_id, args.min_confidence
    );
    let cached_bundles = db.get_all_bundles(Some(&run_id))?;
    println!("Loaded {} cached bundle predictions.", cached_bundles.len());

    check_cancelled(cancel, "Relink")?;
    let unlinked = clean_run_hardlinks(&db, &run_id)?;
    println!("Unlinked {unlinked} previous hard links.");

    let total_relink = cached_bundles.len();
    println!(
        "Materializing hard links for {total_relink} bundles into '{}'...",
        output_dir.display()
    );
    let mut new_ops = Vec::new();
    for (idx, (mut dec, bundle)) in cached_bundles.into_iter().enumerate() {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            if !new_ops.is_empty() {
                db.record_hardlink_operations(&new_ops)?;
            }
            emit_progress(
                progress,
                "relink",
                idx,
                Some(total_relink),
                "Relink cancelled",
                true,
            );
            return Err(anyhow!("Relink cancelled"));
        }
        if dec.final_confidence >= args.min_confidence {
            dec.routing_tier = RoutingTier::ConfirmedSpecies;
        } else if dec.detection_confidence >= 0.25 {
            dec.routing_tier = RoutingTier::NeedsReview;
        } else {
            dec.routing_tier = RoutingTier::NoBirdDetected;
        }

        db.update_bundle_routing_tier(&bundle.bundle_id, dec.routing_tier)?;
        let ops = materialize_bundle_hardlinks(&bundle, &dec, &output_dir, &run_id, false)?;
        new_ops.extend(ops);
        emit_progress(
            progress,
            "relink",
            idx + 1,
            Some(total_relink),
            format!("Relinked {}/{total_relink} bundles", idx + 1),
            false,
        );
        if args.verbose || (idx + 1).is_multiple_of(50) || (idx + 1) == total_relink {
            println!(
                "  Relinked {}/{} bundles ({} links created)...",
                idx + 1,
                total_relink,
                new_ops.len()
            );
        }
    }

    db.record_hardlink_operations(&new_ops)?;
    println!("✓ Re-materialized {} hard links instantly.", new_ops.len());
    Ok(())
}

/// Rolls a run back: unlinks the hard links it materialized and reverts any journaled
/// `in-place-rename` operations, restoring the original source filenames.
///
/// Only rename-mode runs write inside `--input`; hierarchy and in-place runs only unlink links
/// this tool created, and destination inodes are re-verified before unlinking.
fn run_clean(
    args: &CleanArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Clean")?;
    println!("== avicull clean ==");
    emit_progress(progress, "clean", 0, Some(1), "Opening manifest", false);
    check_cancelled(cancel, "Clean")?;
    let (db_path, db) = open_manifest(
        args.io.db.as_deref(),
        args.io.output.as_deref(),
        args.io.input.as_deref(),
        None,
    )?;
    let run_id = resolve_run_id(&db, &db_path, args.run_id.as_deref())?;
    check_cancelled(cancel, "Clean")?;

    println!("Cleaning operations for run '{run_id}'...");
    let count = clean_run_operations(&db, &run_id)?;
    emit_progress(
        progress,
        "clean",
        1,
        Some(1),
        "Cleaned recorded operations",
        false,
    );
    check_cancelled(cancel, "Clean")?;
    println!("✓ Cleaned {count} operations for run '{run_id}'.");
    Ok(())
}

/// Prints stored predictions to stdout as JSON (default), CSV, or an aggregated species table;
/// unrecognised formats fall back to JSON.
fn run_report(
    args: &ReportArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Report")?;
    emit_progress(
        progress,
        "report",
        0,
        None,
        "Loading manifest for report",
        false,
    );
    check_cancelled(cancel, "Report")?;
    let (_, db) = open_manifest(
        args.io.db.as_deref(),
        args.io.output.as_deref(),
        args.io.input.as_deref(),
        None,
    )?;
    let run_id = match &args.run_id {
        Some(id) => Some(id.clone()),
        None => db.get_latest_run_id()?,
    };
    check_cancelled(cancel, "Report")?;
    let cached = db.get_all_bundles(run_id.as_deref())?;
    emit_progress(progress, "report", 1, Some(1), "Report ready", false);
    check_cancelled(cancel, "Report")?;
    print!("{}", render_report(&cached, &args.format)?);
    Ok(())
}

/// Formats cached bundle predictions for terminal output.
///
/// # Errors
/// Returns an error when JSON serialization of the records fails.
#[must_use = "the rendered report must be printed or stored"]
pub fn render_report(cached: &[(BundleDecision, AssetBundle)], format: &str) -> Result<String> {
    let fmt = format.to_lowercase();
    let mut out = String::new();
    if fmt == "csv" {
        out.push_str("bundle_id,trip_folder,original_stem,species,final_conf,routing_tier\n");
        for (dec, b) in cached {
            let _ = writeln!(
                out,
                "{},{},{},{},{:.2},{:?}",
                b.bundle_id,
                b.trip_folder_name,
                b.original_stem,
                dec.assigned_species_slug(),
                dec.final_confidence,
                dec.routing_tier
            );
        }
    } else if fmt == "table" {
        let mut species_stats: std::collections::BTreeMap<String, (usize, f32)> =
            std::collections::BTreeMap::new();
        for (dec, _) in cached {
            let entry = species_stats
                .entry(dec.assigned_species_slug().to_string())
                .or_insert((0, 0.0));
            entry.0 += 1;
            entry.1 += dec.final_confidence;
        }
        let _ = writeln!(
            out,
            "{:<35} | {:<8} | {:<10}",
            "Species Slug", "Count", "Mean Conf"
        );
        let _ = writeln!(out, "{:-<35}-+-{:-<8}-+-{:-<10}", "", "", "");
        for (species, (count, total_conf)) in species_stats {
            let mean_conf = if count > 0 {
                total_conf / count as f32
            } else {
                0.0
            };
            let _ = writeln!(out, "{species:<35} | {count:<8} | {mean_conf:<10.2}");
        }
        let _ = writeln!(out, "\nTotal Bundles: {}", cached.len());
    } else {
        let records: Vec<_> = cached
            .iter()
            .map(|(dec, b)| {
                serde_json::json!({
                    "bundle_id": b.bundle_id,
                    "trip_folder": b.trip_folder_name,
                    "original_stem": b.original_stem,
                    "assigned_species_slug": dec.assigned_species_slug(),
                    "final_confidence": dec.final_confidence,
                    "routing_tier": format!("{:?}", dec.routing_tier),
                })
            })
            .collect();
        out.push_str(&serde_json::to_string_pretty(&records)?);
        out.push('\n');
    }
    Ok(out)
}

/// Renders the model-cache status block for terminal output.
#[must_use = "the rendered status must be printed"]
pub fn render_models_status(cache_dir: &Path) -> String {
    let tax_status = artifact_status(&cache_dir.join("taxonomy.json"));
    let emb_status = artifact_status(&cache_dir.join("species_embeddings.safetensors"));
    let mut out = format!(
        "  - Taxonomy (taxonomy.json):             {tax_status}\n  - Embeddings (species_embeddings.safetensors): {emb_status}\n"
    );

    if let Ok(meta) = std::fs::metadata(cache_dir.join("manifest.json")) {
        if let Ok(mod_time) = meta.modified() {
            if let Ok(dur) = mod_time.elapsed() {
                let days = dur.as_secs() / 86400;
                let _ = writeln!(
                    out,
                    "  - Last Updated:                         {days} day(s) ago"
                );
            }
        }
    }
    out
}

/// Describes a cache artifact by size when present, or as missing.
fn artifact_status(path: &Path) -> String {
    if path.exists() {
        let sz = std::fs::metadata(path).map_or(0, |m| m.len());
        format!("Present ({:.2} MB)", sz as f64 / 1_048_576.0)
    } else {
        MISSING_ARTIFACT.to_string()
    }
}

/// Prints the state of the local model/taxonomy cache, or refreshes it with `update`.
fn run_models(
    args: &ModelsArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    let home = std::env::var("HOME").ok();
    let default_cache = home.map(|h| PathBuf::from(h).join(".cache/avicull/models"));
    let cache_dir: Cow<'_, Path> = match &args.cache_dir {
        Some(dir) => Cow::Borrowed(dir.as_path()),
        None => Cow::Owned(default_cache.unwrap_or_else(|| PathBuf::from("models"))),
    };

    println!("== avicull models ==");
    println!("Avian Model & Taxonomy Cache: '{}'", cache_dir.display());

    if args.action == "update" {
        check_cancelled(cancel, "Models update")?;
        emit_progress(
            progress,
            "models",
            0,
            Some(2),
            "Updating taxonomy and embeddings",
            false,
        );
        println!("Fetching latest Cornell eBird global taxonomy and recomputing embeddings...");
        std::fs::create_dir_all(&cache_dir)?;
        let build_script = crate::classifier::resolve_build_taxonomy_script()?;
        let status =
            crate::organizer::engine::build_taxonomy_embeddings_command(&build_script, &cache_dir)
                .status()?;
        if status.success() {
            check_cancelled(cancel, "Models update")?;
            emit_progress(
                progress,
                "models",
                1,
                Some(2),
                "Syncing regional checklists",
                false,
            );
            crate::classifier::sync_regional_checklists(&cache_dir)?;
            println!(
                "✓ Successfully updated model and taxonomy cache in '{}'",
                cache_dir.display()
            );
            emit_progress(
                progress,
                "models",
                2,
                Some(2),
                "Models cache updated",
                false,
            );
        } else {
            return Err(anyhow!("Failed to update models"));
        }
    } else {
        print!("{}", render_models_status(&cache_dir));
    }
    Ok(())
}

/// Checks for or performs a self-update with progress events and cooperative cancellation.
fn run_update(
    args: &UpdateArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Update")?;
    emit_progress(
        progress,
        "update",
        0,
        Some(1),
        "Checking for updates",
        false,
    );
    check_cancelled(cancel, "Update")?;
    crate::update::perform_self_update(args.check)?;
    emit_progress(
        progress,
        "update",
        1,
        Some(1),
        "Update check complete",
        false,
    );
    check_cancelled(cancel, "Update")?;
    Ok(())
}

/// Prints a built-in help topic, or the topic index when none is given.
///
/// # Errors
/// Returns an error for an unknown help topic.
fn run_help(args: &HelpArgs) -> Result<()> {
    let topic = match args.topic.as_deref() {
        Some(t) => Some(t.parse::<crate::help::HelpTopic>()?),
        None => None,
    };
    print!("{}", crate::help::render_help(topic));
    Ok(())
}

/// Regenerates the standalone HTML catalog from the manifest.
fn run_render_catalog(
    args: &RenderCatalogArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Render catalog")?;
    println!("== avicull render-catalog ==");
    emit_progress(
        progress,
        "render-catalog",
        0,
        Some(1),
        "Rendering HTML catalog",
        false,
    );
    check_cancelled(cancel, "Render catalog")?;
    let catalog_path = crate::organizer::render_catalog_standalone(args)?;
    emit_progress(
        progress,
        "render-catalog",
        1,
        Some(1),
        "Rendered HTML catalog",
        false,
    );
    check_cancelled(cancel, "Render catalog")?;
    println!(
        "✓ Successfully rendered HTML catalog at '{}'",
        catalog_path.display()
    );
    Ok(())
}

/// Applies a user-specified species/category override, updates the manifest, renames files in
/// `in-place-rename` mode, and regenerates the catalog.
fn run_correct(
    args: &CorrectArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Correct")?;
    println!("== avicull correct ==");
    emit_progress(
        progress,
        "correct",
        0,
        Some(1),
        "Applying correction",
        false,
    );
    check_cancelled(cancel, "Correct")?;

    let (db_path, db) = open_existing_manifest(
        args.io.db.as_deref(),
        args.io.output.as_deref(),
        args.io.input.as_deref(),
        args.mode,
    )?;

    let mode = if let Some(m) = args.mode {
        m
    } else if let Ok(Some(m)) = db.get_latest_run_mode() {
        m
    } else if args.io.output.is_some() || db_path.to_string_lossy().contains(DEFAULT_OUTPUT_DIR) {
        OrganizationMode::HierarchicalHardlinkHierarchy
    } else {
        OrganizationMode::InPlace
    };

    let operating_root = match mode {
        OrganizationMode::HierarchicalHardlinkHierarchy => args
            .io
            .output
            .clone()
            .or_else(|| args.io.input.as_ref().map(|p| p.join(DEFAULT_OUTPUT_DIR)))
            .unwrap_or_else(|| resolve_operating_root(&db_path)),
        OrganizationMode::InPlace | OrganizationMode::InPlaceRename => args
            .io
            .input
            .clone()
            .unwrap_or_else(|| resolve_operating_root(&db_path)),
    };

    check_cancelled(cancel, "Correct")?;
    let edit_options = crate::organizer::EditOptions {
        no_prompt: args.no_prompt,
        refresh_catalog: true,
        propagate_burst: args.propagate_burst,
    };
    let results = if args.validate {
        crate::organizer::apply_bundle_validation_ext(
            &db,
            &operating_root,
            mode,
            &args.file,
            args.io.input.as_deref(),
            edit_options,
        )?
        .updated
    } else {
        crate::organizer::apply_bundle_correction_ext(
            &db,
            &operating_root,
            mode,
            &args.file,
            &args.category,
            &args.species,
            args.io.input.as_deref(),
            edit_options,
        )?
        .updated
    };
    emit_progress(progress, "correct", 1, Some(1), "Applied correction", false);
    check_cancelled(cancel, "Correct")?;

    print!("{}", render_correction_summary(&results));
    Ok(())
}

/// Formats the confirmation lines for a species/category override.
#[must_use = "the rendered summary must be printed"]
pub fn render_correction_summary(corrections: &[(BundleDecision, AssetBundle)]) -> String {
    let mut out = String::new();
    for (updated_dec, bundle) in corrections {
        let _ = writeln!(
            out,
            "✓ Reclassified '{}' to '{}' (routing_tier: {:?}, is_user_override: 1).",
            bundle.original_stem,
            updated_dec.assigned_species_slug(),
            updated_dec.routing_tier
        );
    }
    out
}

/// Assigns or overrides the geographic location of a directory or individual bundle and
/// regenerates the catalog when the operating root exists.
fn run_location(
    args: LocationArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Location")?;
    println!("== avicull location ==");
    emit_progress(
        progress,
        "location",
        0,
        Some(1),
        "Applying location override",
        false,
    );
    check_cancelled(cancel, "Location")?;

    let reclassify = args.reclassify;
    let io = args.io.clone();
    let (db_path, db) = open_existing_manifest(
        args.io.db.as_deref(),
        args.io.output.as_deref(),
        args.io.input.as_deref(),
        None,
    )?;
    check_cancelled(cancel, "Location")?;
    let _ = confirm_location(&db, &db_path, args)?;
    emit_progress(progress, "location", 1, Some(1), "Location updated", false);
    check_cancelled(cancel, "Location")?;
    println!("✓ Location updated");

    if reclassify {
        let input = io.input.unwrap_or_else(|| PathBuf::from("."));
        let organize_args = crate::cli::OrganizeArgs {
            input,
            output: io.output,
            reclassify: true,
            ..Default::default()
        };
        crate::organizer::run_organize_with_options(&organize_args, None, progress, cancel)?;
    }

    Ok(())
}

/// Resolves a `--location` value (place name or coordinates) through the embedded gazetteer.
///
/// # Errors
/// Returns an error naming the offending input when neither coordinates nor a place match.
pub fn resolve_location_override(
    location: &str,
) -> Result<crate::location::resolver::ResolvedLocation> {
    let engine = GazetteerEngine::load_embedded()?;
    crate::location::resolver::resolve_from_override(location, &engine).ok_or_else(|| {
        anyhow!(
            "Could not resolve location '{location}'. Specify 'lat, lon' (e.g. '34.1526, 77.5771') or a known place name."
        )
    })
}

pub use crate::organizer::{revert_location_entries, LocationOutcome, LocationUndoEntry};

/// Applies the override and builds the confirmation block for the `location` command.
///
/// # Errors
/// Returns an error if the SQLite manifest cannot be locked, queried, or written.
pub fn confirm_location(db: &ManifestDb, db_path: &Path, args: LocationArgs) -> Result<String> {
    let resolved = resolve_location_override(&args.location)?;
    let directory_key = args.dir.unwrap_or_else(|| ".".to_string());
    let outcome = crate::organizer::apply_location_ext(
        db,
        db_path,
        &directory_key,
        args.file.as_deref(),
        &resolved,
        crate::organizer::EditOptions {
            no_prompt: true,
            refresh_catalog: true,
            propagate_burst: false,
        },
    )?;
    let refreshed = if outcome.catalog_path.is_none() {
        refresh_catalog_after_location(db, &resolve_operating_root(db_path))
    } else {
        None
    };

    let mut confirmation = outcome.summary;
    if let Some(path) = &outcome.catalog_path {
        let _ = write!(
            confirmation,
            "\n✓ Wrote catalog with updated locations to '{}'",
            path.display()
        );
    }
    if let Some(path) = refreshed {
        let _ = write!(
            confirmation,
            "\n✓ Regenerated photo catalog with updated locations at '{}'",
            path.display()
        );
    }
    Ok(confirmation)
}

/// Regenerates the project catalog after a directory-level location change.
///
/// The HTML is rendered through a local binding so the confirmation line printed by the caller
/// is the only output of this module that carries the resolved coordinates.
pub fn refresh_catalog_after_location(db: &ManifestDb, operating_root: &Path) -> Option<PathBuf> {
    if !operating_root.exists() {
        return None;
    }
    let catalog = crate::organizer::project_legacy_catalog(db, operating_root, None, None).ok()?;
    let destination = operating_root.join(crate::catalog::DEFAULT_CATALOG_FILENAME);
    crate::catalog::generate_html_catalog_with_policy(
        &catalog.trip_name,
        &catalog.items,
        catalog.mode,
        &destination,
        crate::catalog::ThumbnailEmbeddingPolicy::Auto,
    )
    .ok()?;
    Some(destination)
}

/// Applies a resolved location to one photo bundle (when `file_target` is set) or to a directory
/// key, writing through parent rollups child-first and refreshing the catalog.
///
/// Delegates to [`crate::organizer::apply_location_ext`] with catalog refresh enabled.
///
/// # Errors
/// Returns an error when the named bundle is absent/ambiguous, an owning child manifest is
/// missing or unreadable, the manifest write fails, or the per-bundle catalog cannot be regenerated.
pub fn apply_location(
    db: &ManifestDb,
    directory_key: &str,
    file_target: &Option<String>,
    resolved: &crate::location::resolver::ResolvedLocation,
) -> Result<LocationOutcome> {
    crate::organizer::apply_location_ext(
        db,
        Path::new(""),
        directory_key,
        file_target.as_deref(),
        resolved,
        crate::organizer::EditOptions {
            no_prompt: true,
            refresh_catalog: true,
            propagate_burst: false,
        },
    )
}

/// Generates a trimmed local dataset for offline testing from a user photo tree.
fn run_create_mock_dataset(args: CreateMockDatasetArgs) -> Result<()> {
    let target_dir = args.target.unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/local_user_samples")
    });

    println!(
        "Creating minimal local test dataset in '{}' from '{}'...",
        target_dir.display(),
        args.source.display()
    );

    let options = crate::dataset::MiniDatasetOptions {
        source_dir: args.source,
        target_dir,
        force: args.force,
        curated_samples: crate::dataset::default_curated_samples(),
        gazetteers: crate::dataset::default_gazetteers(),
    };

    let result = crate::dataset::create_mini_dataset(&options)?;

    println!(
        "\nSuccessfully created mini dataset with {} files ({:.2} MB).",
        result.copied_files_count,
        result.total_bytes as f64 / 1_048_576.0
    );

    Ok(())
}

/// Discovers `avicull_catalog_files/previews` and `.avicull/previews` directories beneath `root`
/// without descending into skipped directories (including `previews/` itself).
fn discover_preview_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for entry in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if !e.file_type().is_dir() {
                return false;
            }
            e.file_name()
                .to_str()
                .is_none_or(|name| !crate::scanner::should_skip_dir(name))
        })
        .flatten()
    {
        if !entry.file_type().is_dir() {
            continue;
        }
        for catalog_dir in [
            crate::catalog::CATALOG_FILES_DIR,
            crate::catalog::LEGACY_CATALOG_FILES_DIR,
        ] {
            let previews = entry.path().join(catalog_dir).join("previews");
            if previews.is_dir() {
                dirs.push(previews);
            }
        }
    }
    dirs.sort();
    dirs
}

/// Counts legacy `.jpg`/`.jpeg` preview files and their total byte size inside `previews_dir`.
fn count_legacy_jpg_previews(previews_dir: &Path) -> (usize, u64) {
    let mut count = 0usize;
    let mut bytes = 0u64;
    if let Ok(entries) = std::fs::read_dir(previews_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
            {
                count += 1;
                if let Ok(meta) = entry.metadata() {
                    bytes += meta.len();
                }
            }
        }
    }
    (count, bytes)
}

/// Zero-ML, zero-SQLite compaction of legacy `.jpg`/`.jpeg` previews to 800px lossy WebP Q75.
fn run_compact_previews(
    args: &CompactPreviewsArgs,
    progress: Option<&ProgressSink>,
    cancel: Option<&CancelToken>,
) -> Result<()> {
    check_cancelled(cancel, "Preview compaction")?;
    println!("== avicull compact-previews ==");
    if !args.input.is_dir() {
        return Err(anyhow!(
            "Input directory '{}' does not exist or is not a directory.",
            args.input.display()
        ));
    }

    let preview_dirs = discover_preview_dirs(&args.input);
    if preview_dirs.is_empty() {
        println!(
            "No preview directories found under '{}'.",
            args.input.display()
        );
        return Ok(());
    }

    let mut total_converted = 0usize;
    let mut total_skipped = 0usize;
    let mut total_failed = 0usize;
    let mut total_legacy_count = 0usize;
    let mut total_legacy_bytes = 0u64;
    let total_dirs = preview_dirs.len();

    for (idx, previews_dir) in preview_dirs.iter().enumerate() {
        check_cancelled(cancel, "Preview compaction")?;
        let (count, bytes) = count_legacy_jpg_previews(previews_dir);
        if count == 0 {
            emit_progress(
                progress,
                "compact-previews",
                idx + 1,
                Some(total_dirs),
                format!("No legacy JPEGs in {}", previews_dir.display()),
                false,
            );
            continue;
        }
        total_legacy_count += count;
        total_legacy_bytes += bytes;

        if args.dry_run {
            println!(
                "  [dry-run] {}: {} legacy JPEG preview(s) ({:.2} MB)",
                previews_dir.display(),
                count,
                bytes as f64 / 1_048_576.0
            );
            emit_progress(
                progress,
                "compact-previews",
                idx + 1,
                Some(total_dirs),
                format!("Scanned {}", previews_dir.display()),
                false,
            );
            continue;
        }

        let stats = crate::catalog::migrate_legacy_jpg_previews(previews_dir);
        total_converted += stats.converted;
        total_skipped += stats.skipped;
        total_failed += stats.failed;
        println!(
            "  {}: {} converted, {} removed (already WebP), {} failed ({:.2} MB source)",
            previews_dir.display(),
            stats.converted,
            stats.skipped,
            stats.failed,
            bytes as f64 / 1_048_576.0
        );
        emit_progress(
            progress,
            "compact-previews",
            idx + 1,
            Some(total_dirs),
            format!(
                "Compacted {} ({} converted, {} skipped, {} failed)",
                previews_dir.display(),
                stats.converted,
                stats.skipped,
                stats.failed
            ),
            stats.failed > 0,
        );
    }

    if args.dry_run {
        println!(
            "✓ Dry run complete: {total_legacy_count} legacy JPEG preview(s) ({:.2} MB) across {} preview directory(s).",
            total_legacy_bytes as f64 / 1_048_576.0,
            preview_dirs.len()
        );
    } else {
        println!(
            "✓ Compaction complete: {total_converted} converted, {total_skipped} removed (already WebP), {total_failed} failed."
        );
        if total_converted > 0 || total_skipped > 0 {
            println!(
                "Tip: Refresh catalogs without ML using: avicull organize-all --input \"{}\" --view-only",
                args.input.display()
            );
        }
    }

    Ok(())
}
