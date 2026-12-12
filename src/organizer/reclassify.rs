//! # Reclassification & Disk State Synchronization
//!
//! Pure predicates (`should_reclassify_bundle`), human-review preservation
//! (`restore_human_reviewed_decision`), and post-reclassification disk sync
//! for `--mode hierarchy` and `--mode in-place-rename`.

use super::hardlinks::materialize_bundle_hardlinks;
use super::inplace::execute_inplace_bundle_rename_with_category;
use crate::db::{HardlinkOperation, ManifestDb};
use crate::types::{AssetBundle, BundleDecision, OrganizationMode, ReclassifyMode, RoutingTier};
use anyhow::Result;
use std::fs;
use std::path::Path;

/// Determines whether `bundle` should be re-run through ML inference under `mode`.
///
/// Human-reviewed bundles (`decision.is_human_reviewed()`) are **always**
/// skipped, even under [`ReclassifyMode::Forced`].
///
/// # Arguments
/// * `decision` - Existing [`BundleDecision`] from SQLite.
/// * `mode` - Active [`ReclassifyMode`].
///
/// # Returns
/// `true` if the bundle should be queued for ML inference.
#[must_use]
pub fn should_reclassify_bundle(decision: &BundleDecision, mode: ReclassifyMode) -> bool {
    if decision.is_human_reviewed() {
        return false;
    }
    match mode {
        ReclassifyMode::Fast => false,
        ReclassifyMode::Forced | ReclassifyMode::ForcedAll => true,
    }
}

/// Preserves a human-reviewed [`BundleDecision`] verbatim without overwriting
/// its classification, tier, or review state.
///
/// # Arguments
/// * `existing` - Existing human-reviewed [`BundleDecision`].
///
/// # Returns
/// Cloned [`BundleDecision`] with human review intact.
#[must_use]
pub fn restore_human_reviewed_decision(existing: &BundleDecision) -> BundleDecision {
    existing.clone()
}

/// Synchronizes on-disk hardlinks or in-place filenames when `--reclassify`
/// changes a bundle's `routing_tier` or `classification`.
///
/// # Arguments
/// * `mode` - Active [`OrganizationMode`].
/// * `bundle` - The [`AssetBundle`] whose disk state should be synced.
/// * `decision` - Updated [`BundleDecision`].
/// * `output_root` - Root hierarchy directory (used in `HierarchicalHardlinkHierarchy`).
/// * `db` - Open [`ManifestDb`] handle for looking up prior hardlink operations.
/// * `run_id` - Current run identifier.
/// * `dry_run` - If `true`, skips filesystem mutations.
///
/// # Returns
/// Vector of [`HardlinkOperation`]s performed during sync.
///
/// # Errors
/// Returns an error if unlinking old hardlinks, materializing new hardlinks,
/// or renaming in-place files fails.
pub fn sync_bundle_disk_state_after_reclassify(
    mode: OrganizationMode,
    bundle: &AssetBundle,
    decision: &BundleDecision,
    output_root: &Path,
    db: &ManifestDb,
    run_id: &str,
    dry_run: bool,
) -> Result<Vec<HardlinkOperation>> {
    match mode {
        OrganizationMode::InPlace => Ok(Vec::new()),
        OrganizationMode::HierarchicalHardlinkHierarchy => {
            if !dry_run {
                if let Ok(ops) = db.get_bundle_operations(&bundle.bundle_id) {
                    for op in ops {
                        if op.operation_type == "hardlink" && op.dest_path.exists() {
                            let _ = fs::remove_file(&op.dest_path);
                        }
                    }
                }
            }
            materialize_bundle_hardlinks(bundle, decision, output_root, run_id, dry_run)
        }
        OrganizationMode::InPlaceRename => {
            if dry_run {
                return Ok(Vec::new());
            }
            let category = decision.classification.category.as_str();
            let subject = match decision.routing_tier {
                RoutingTier::ConfirmedSpecies => decision
                    .classification
                    .entity_slug
                    .as_deref()
                    .unwrap_or("Unknown"),
                RoutingTier::NeedsReview => {
                    let s = decision
                        .classification
                        .entity_slug
                        .as_deref()
                        .unwrap_or("Unknown");
                    // Prefix handled by execute_inplace_bundle_rename_with_category or Needs_Review_
                    return Ok(execute_inplace_bundle_rename_with_category(
                        bundle,
                        category,
                        &format!("Needs_Review_{s}"),
                        None,
                        None,
                    )?
                    .into_iter()
                    .map(|(src, dst)| HardlinkOperation {
                        op_id: None,
                        run_id: run_id.to_string(),
                        bundle_id: bundle.bundle_id.clone(),
                        source_path: src,
                        dest_path: dst,
                        source_inode: bundle.source_inode,
                        status: "renamed".to_string(),
                        operation_type: "inplace_rename".to_string(),
                        executed_at: Some(chrono::Utc::now().to_rfc3339()),
                    })
                    .collect());
                }
                RoutingTier::NoBirdDetected => return Ok(Vec::new()),
            };
            let renames =
                execute_inplace_bundle_rename_with_category(bundle, category, subject, None, None)?;
            Ok(renames
                .into_iter()
                .map(|(src, dst)| HardlinkOperation {
                    op_id: None,
                    run_id: run_id.to_string(),
                    bundle_id: bundle.bundle_id.clone(),
                    source_path: src,
                    dest_path: dst,
                    source_inode: bundle.source_inode,
                    status: "renamed".to_string(),
                    operation_type: "inplace_rename".to_string(),
                    executed_at: Some(chrono::Utc::now().to_rfc3339()),
                })
                .collect())
        }
    }
}
