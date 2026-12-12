//! # Bundle Hardlink Materialization & Run Rollback
//!
//! Materializes zero-byte POSIX hard links (`std::fs::hard_link`) for
//! classified [`AssetBundle`]s in `--mode hierarchy`, with atomic co-suffixing
//! for colliding bundles, `st_ino` parity verification, partial-failure
//! rollback, and `avicull clean` run rollback.

use super::naming::{
    build_output_destination_path, format_destination_filename, sanitize_species_slug,
    split_stem_and_compound_ext,
};
use crate::db::{HardlinkOperation, ManifestDb};
use crate::types::{AssetBundle, BundleDecision, RoutingTier};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Computes the target directory for a bundle decision using a singular category.
///
/// # Arguments
/// * `output_root` - Root hierarchy directory.
/// * `category` - Singular taxonomic or genre category (e.g., `"Bird"`).
/// * `decision` - Classification decision for the bundle.
///
/// # Returns
/// Target [`PathBuf`] for the bundle's hardlinks.
#[must_use]
pub fn compute_target_dir_with_category(
    output_root: &Path,
    category: &str,
    decision: &BundleDecision,
) -> PathBuf {
    let subject_slug = decision
        .classification
        .entity_slug
        .as_deref()
        .unwrap_or("");
    build_output_destination_path(output_root, category, subject_slug, decision.routing_tier)
}

/// Computes the target directory for a bundle decision, inferring category from `decision.classification`.
///
/// # Arguments
/// * `output_root` - Root hierarchy directory.
/// * `decision` - Classification decision for the bundle.
///
/// # Returns
/// Target [`PathBuf`] for the bundle's hardlinks.
#[must_use]
pub fn compute_target_dir(output_root: &Path, decision: &BundleDecision) -> PathBuf {
    let category = decision.classification.category.as_str();
    compute_target_dir_with_category(output_root, category, decision)
}

/// Resolves a bundle-wide collision counter so primary, companion, and sidecar files
/// receive the identical `_{counter}` suffix before their compound extension.
fn resolve_bundle_collision_counter(
    target_dir: &Path,
    primary_dst_filename: &str,
    primary_src_ino: u64,
) -> Option<usize> {
    let mut candidate = target_dir.join(primary_dst_filename);
    let mut counter = 0usize;
    let (stem, remainder) = split_stem_and_compound_ext(primary_dst_filename);

    while candidate.exists() {
        if let Ok(meta) = fs::metadata(&candidate) {
            if meta.ino() == primary_src_ino {
                return if counter == 0 { None } else { Some(counter) };
            }
            counter += 1;
            let suffixed = format!("{stem}_{counter}{remainder}");
            candidate = target_dir.join(suffixed);
        } else {
            break;
        }
    }

    if counter == 0 {
        None
    } else {
        Some(counter)
    }
}

/// Applies an optional `_{counter}` suffix before the compound extension of `filename`.
fn apply_collision_suffix(filename: &str, counter: Option<usize>) -> String {
    match counter {
        Some(c) => {
            let (stem, remainder) = split_stem_and_compound_ext(filename);
            format!("{stem}_{c}{remainder}")
        }
        None => filename.to_string(),
    }
}

/// Materializes POSIX hard links for all files in `bundle` under `output_root`.
///
/// # Arguments
/// * `bundle` - Source [`AssetBundle`] containing primary, companion, and sidecar paths.
/// * `decision` - [`BundleDecision`] determining destination tier and species folder.
/// * `output_root` - Root hierarchy directory.
/// * `run_id` - Unique run identifier for SQLite operation journaling.
/// * `dry_run` - If `true`, plans operations without mutating the filesystem.
///
/// # Returns
/// A vector of [`HardlinkOperation`] records for the bundle.
///
/// # Errors
/// Returns an error if directory creation, `stat`, `hard_link`, or inode parity
/// verification fails. On partial failure, any newly created hardlinks for this
/// bundle are unlinked before returning the error.
pub fn materialize_bundle_hardlinks(
    bundle: &AssetBundle,
    decision: &BundleDecision,
    output_root: &Path,
    run_id: &str,
    dry_run: bool,
) -> Result<Vec<HardlinkOperation>> {
    let category = decision.classification.category.as_str();
    materialize_bundle_hardlinks_with_category(
        bundle,
        decision,
        category,
        output_root,
        run_id,
        dry_run,
    )
}

/// Materializes POSIX hard links for all files in `bundle` under `output_root`
/// using an explicit `category`.
///
/// # Arguments
/// * `bundle` - Source [`AssetBundle`] containing primary, companion, and sidecar paths.
/// * `decision` - [`BundleDecision`] determining destination tier and species folder.
/// * `category` - Explicit singular category name (e.g., `"Bird"`).
/// * `output_root` - Root hierarchy directory.
/// * `run_id` - Unique run identifier for SQLite operation journaling.
/// * `dry_run` - If `true`, plans operations without mutating the filesystem.
///
/// # Returns
/// A vector of [`HardlinkOperation`] records for the bundle.
///
/// # Errors
/// Returns an error if directory creation, `stat`, `hard_link`, or inode parity
/// verification fails. On partial failure, any newly created hardlinks for this
/// bundle are unlinked before returning the error.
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

    let mut files_to_link = Vec::new();
    files_to_link.push(bundle.primary_image.clone());
    files_to_link.extend(bundle.companion_images.iter().cloned());
    files_to_link.extend(bundle.sidecar_files.iter().cloned());

    let capture_date = bundle.capture_timestamp_ms.and_then(|ms| {
        chrono::DateTime::from_timestamp_millis(ms).map(|dt| dt.format("%Y-%m-%d").to_string())
    });
    let inferred_location = bundle
        .resolved_location_name
        .as_deref()
        .map(sanitize_species_slug);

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

    let needs_trip_prefix = normal_dst_path.exists()
        && fs::metadata(&normal_dst_path).is_ok_and(|meta| meta.ino() != bundle.source_inode);

    let trip_slug = if needs_trip_prefix {
        Some(sanitize_species_slug(&bundle.trip_folder_name))
    } else {
        None
    };

    let primary_with_trip = format_destination_filename(
        &primary_filename,
        decision.final_confidence,
        trip_slug.as_deref(),
        capture_date.as_deref(),
        inferred_location.as_deref(),
    );
    // When a trip prefix was needed the prefixed name is fresh, so the
    // per-file loop below must still suffix a coincidental collision with
    // `_{counter}` *before* the extension (pre-refactor behavior). Resolve
    // the counter against the prefixed name; if the primary itself is free
    // but a sidecar collides, the loop's extra_counter still handles it.
    let bundle_counter =
        resolve_bundle_collision_counter(&target_dir, &primary_with_trip, bundle.source_inode);

    let mut operations = Vec::new();
    let mut created_links: Vec<PathBuf> = Vec::new();
    let now = Utc::now().to_rfc3339();

    for src_path in files_to_link {
        let src_filename = src_path
            .file_name()
            .map_or_else(|| "file".to_string(), |f| f.to_string_lossy().to_string());

        let base_dst_filename = format_destination_filename(
            &src_filename,
            decision.final_confidence,
            trip_slug.as_deref(),
            capture_date.as_deref(),
            inferred_location.as_deref(),
        );
        let dst_filename = apply_collision_suffix(&base_dst_filename, bundle_counter);
        let mut dst_path = target_dir.join(dst_filename);

        let src_meta = match fs::metadata(&src_path) {
            Ok(m) => m,
            Err(e) => {
                for created in &created_links {
                    let _ = fs::remove_file(created);
                }
                return Err(e).with_context(|| {
                    format!("Failed to stat source file: {}", src_path.display())
                });
            }
        };
        let src_ino = src_meta.ino();

        let mut status = "planned".to_string();
        let mut extra_counter = bundle_counter.unwrap_or(0) + 1;
        while dst_path.exists() {
            if let Ok(dst_meta) = fs::metadata(&dst_path) {
                if dst_meta.ino() == src_ino {
                    status = "already_linked".to_string();
                    break;
                }
                let next_name = apply_collision_suffix(&base_dst_filename, Some(extra_counter));
                dst_path = target_dir.join(next_name);
                extra_counter += 1;
            } else {
                break;
            }
        }

        if !dry_run && status != "already_linked" {
            if let Err(e) = fs::hard_link(&src_path, &dst_path) {
                for created in &created_links {
                    let _ = fs::remove_file(created);
                }
                return Err(e).with_context(|| {
                    format!(
                        "Failed to create hard link from '{}' to '{}'",
                        src_path.display(),
                        dst_path.display()
                    )
                });
            }
            let dst_meta = match fs::metadata(&dst_path) {
                Ok(m) => m,
                Err(e) => {
                    let _ = fs::remove_file(&dst_path);
                    for created in &created_links {
                        let _ = fs::remove_file(created);
                    }
                    return Err(e).with_context(|| {
                        format!(
                            "Failed to stat hard link destination '{}'",
                            dst_path.display()
                        )
                    });
                }
            };
            if dst_meta.ino() != src_ino {
                let _ = fs::remove_file(&dst_path);
                for created in &created_links {
                    let _ = fs::remove_file(created);
                }
                bail!(
                    "Inode parity check failed for '{}' (src_ino={}, dst_ino={})",
                    dst_path.display(),
                    src_ino,
                    dst_meta.ino()
                );
            }
            created_links.push(dst_path.clone());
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
/// preserving original source files and cleaning up empty directories.
///
/// # Arguments
/// * `db` - Open [`ManifestDb`] handle.
/// * `run_id` - Run identifier whose operations should be rolled back.
///
/// # Returns
/// Number of operations rolled back.
///
/// # Errors
/// Returns an error if querying operations or filesystem rollback fails.
pub fn clean_run_operations(db: &ManifestDb, run_id: &str) -> Result<usize> {
    let ops = db.get_run_operations(run_id)?;
    let has_inplace = ops.iter().any(|op| op.operation_type == "inplace_rename");
    if has_inplace {
        clean_run_inplace(db, run_id)
    } else {
        clean_run_hardlinks(db, run_id)
    }
}

/// Unlinks generated hard links for a given run ID, preserving original source files.
///
/// # Arguments
/// * `db` - Open [`ManifestDb`] handle.
/// * `run_id` - Run identifier whose hardlinks should be unlinked.
///
/// # Returns
/// Number of hardlink files unlinked.
///
/// # Errors
/// Returns an error if querying operations or unlinking fails.
pub fn clean_run_hardlinks(db: &ManifestDb, run_id: &str) -> Result<usize> {
    let ops = db.get_run_operations(run_id)?;
    let mut unlinked = 0;

    for op in &ops {
        if op.operation_type == "hardlink"
            && (op.status == "linked" || op.status == "already_linked")
            && op.dest_path.exists()
        {
            fs::remove_file(&op.dest_path).with_context(|| {
                format!("Failed to unlink hard link '{}'", op.dest_path.display())
            })?;
            unlinked += 1;

            let mut dir = op.dest_path.parent();
            while let Some(d) = dir {
                if d.file_name().is_some_and(|n| n == "birds_hierarchy") {
                    break;
                }
                if fs::read_dir(d).is_ok_and(|mut r| r.next().is_none()) {
                    let _ = fs::remove_dir(d);
                    dir = d.parent();
                } else {
                    break;
                }
            }
        }
    }

    Ok(unlinked)
}

/// Rolls back in-place file renames for a given run ID, restoring original filenames.
///
/// # Arguments
/// * `db` - Open [`ManifestDb`] handle.
/// * `run_id` - Run identifier whose in-place renames should be rolled back.
///
/// # Returns
/// Number of files restored to their original paths.
///
/// # Errors
/// Returns an error if querying operations or renaming fails.
pub fn clean_run_inplace(db: &ManifestDb, run_id: &str) -> Result<usize> {
    let ops = db.get_run_operations(run_id)?;
    let mut restored = 0;

    for op in &ops {
        if op.operation_type == "inplace_rename"
            && op.status == "renamed"
            && op.dest_path.exists()
            && !op.source_path.exists()
        {
            fs::rename(&op.dest_path, &op.source_path).with_context(|| {
                format!(
                    "Failed to restore '{}' -> '{}'",
                    op.dest_path.display(),
                    op.source_path.display()
                )
            })?;
            restored += 1;
        }
    }

    Ok(restored)
}
