//! # Reclassification & Disk State Synchronization
//!
//! Pure predicates (`should_reclassify_bundle`), human-review preservation
//! (`restore_human_reviewed_decision`), and post-reclassification disk sync
//! for `--mode hierarchy` and `--mode in-place-rename`.

use super::hardlinks::materialize_bundle_hardlinks;
use super::inplace::execute_inplace_bundle_rename_with_category;
use crate::db::{HardlinkOperation, ManifestDb};
use crate::types::{
    AssetBundle, AssetCategory, BundleDecision, OrganizationMode, ReclassifyMode, RoutingTier,
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Diff row comparing a bundle's persisted decision against its proposed
/// decision from a non-mutating cached-embedding reclassification preview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReclassifyDiffRow {
    pub bundle_id: String,
    pub original_stem: String,
    pub relative_path: Option<String>,
    pub current_category: AssetCategory,
    pub current_species_slug: String,
    pub current_tier: RoutingTier,
    pub current_confidence: f32,
    pub proposed_category: AssetCategory,
    pub proposed_species_slug: String,
    pub proposed_tier: RoutingTier,
    pub proposed_confidence: f32,
    pub is_human_reviewed: bool,
    pub missing_embedding: bool,
    pub changed: bool,
}

impl ReclassifyDiffRow {
    /// Returns `true` when `live` matches this row's captured preview state and is still
    /// unreviewed, meaning the preview proposal can safely be applied to the live manifest.
    #[must_use]
    pub fn matches_live(&self, live: &BundleDecision) -> bool {
        if live.is_human_reviewed() {
            return false;
        }
        super::resolve_category_for_decision(live) == self.current_category
            && live.assigned_species_slug() == self.current_species_slug
            && live.routing_tier == self.current_tier
            && (live.final_confidence - self.current_confidence).abs() <= 1e-4
    }
}

/// Returns `true` if `embedding` is a valid non-zero 512-dimensional vector.
#[must_use]
pub(crate) fn has_valid_embedding(embedding: &[f32]) -> bool {
    embedding.len() == 512 && embedding.iter().any(|&v| v != 0.0)
}

/// Builds deterministic diff rows comparing existing manifest records against
/// proposed decisions produced by the shared cached-embedding scoring helper.
///
/// Human-reviewed rows ([`BundleDecision::is_human_reviewed`]) and rows lacking
/// a valid 512-d embedding are kept at their current values with `changed = false`.
#[must_use]
pub(crate) fn build_reclassify_diff_rows(
    existing_records: &[(BundleDecision, AssetBundle)],
    proposed_decisions: &[BundleDecision],
    embedding_map: &HashMap<String, Vec<f32>>,
) -> Vec<ReclassifyDiffRow> {
    let proposed_by_id: HashMap<&str, &BundleDecision> = proposed_decisions
        .iter()
        .map(|d| (d.bundle_id.as_str(), d))
        .collect();

    let mut rows = Vec::with_capacity(existing_records.len());
    for (current_dec, bundle) in existing_records {
        let current_category = super::resolve_category_for_decision(current_dec);
        let current_species_slug = current_dec.assigned_species_slug().to_string();
        let current_tier = current_dec.routing_tier;
        let current_confidence = current_dec.final_confidence;

        let is_human_reviewed = current_dec.is_human_reviewed();
        let missing_embedding = !embedding_map
            .get(&bundle.bundle_id)
            .is_some_and(|e| has_valid_embedding(e));

        let (proposed_category, proposed_species_slug, proposed_tier, proposed_confidence, changed) =
            if is_human_reviewed || missing_embedding {
                (
                    current_category.clone(),
                    current_species_slug.clone(),
                    current_tier,
                    current_confidence,
                    false,
                )
            } else if let Some(proposed_dec) = proposed_by_id.get(bundle.bundle_id.as_str()) {
                let prop_cat = super::resolve_category_for_decision(proposed_dec);
                let prop_slug = proposed_dec.assigned_species_slug().to_string();
                let prop_tier = proposed_dec.routing_tier;
                let prop_conf = proposed_dec.final_confidence;
                let is_changed = prop_cat != current_category
                    || prop_slug != current_species_slug
                    || prop_tier != current_tier
                    || (prop_conf - current_confidence).abs() > 1e-4;
                (prop_cat, prop_slug, prop_tier, prop_conf, is_changed)
            } else {
                (
                    current_category.clone(),
                    current_species_slug.clone(),
                    current_tier,
                    current_confidence,
                    false,
                )
            };

        rows.push(ReclassifyDiffRow {
            bundle_id: bundle.bundle_id.clone(),
            original_stem: bundle.original_stem.clone(),
            relative_path: bundle
                .relative_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            current_category,
            current_species_slug,
            current_tier,
            current_confidence,
            proposed_category,
            proposed_species_slug,
            proposed_tier,
            proposed_confidence,
            is_human_reviewed,
            missing_embedding,
            changed,
        });
    }

    rows.sort_by(|a, b| a.bundle_id.cmp(&b.bundle_id));
    rows
}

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
