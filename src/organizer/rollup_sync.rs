//! # Parent Rollup Write-Through, Deferred HTML & Undo Snapshots
//!
//! Coordinates authoritative child-first edits when operating on a rolled-up parent manifest:
//! 1. Detects owning child manifests via `parent_child_sync`.
//! 2. Verifies every owning child manifest exists and is readable before mutating anything.
//! 3. Applies DB and disk mutations to the child manifest first, capturing undo snapshots.
//! 4. Mirrors the exact decision, override, location, and rebased path into the parent manifest
//!    (and parent hierarchy links when present).
//! 5. Rolls back child mutations if parent sync fails, naming both manifest paths if rollback fails.
//! 6. Defers `catalog.html` regeneration when `EditOptions::refresh_catalog` is `false`.

use crate::catalog::resolve_operating_root;
use crate::db::{ChildSyncRecord, ManifestDb};
use crate::location::resolver::ResolvedLocation;
use crate::organizer::correct::{
    apply_single_bundle_correction, apply_single_bundle_validation, prune_empty_hierarchy_dirs,
    relocate_bundle_hardlinks, resolve_species_and_category_with_prompt,
    resolve_target_bundles_for_action_with_prompt, select_target_bundle_with_prompt,
    ClassificationResolution, RelocateContext,
};
use crate::organizer::{
    build_output_destination_path, is_path_under_root, rebase_bundle_to_operating_root,
    resolve_rebased_hierarchy_dest, resolve_rebased_inplace_bundle_paths,
};
use crate::storage::detect_storage_backend;
use crate::types::{AssetBundle, BundleDecision, OrganizationMode, RoutingTier};
use anyhow::{anyhow, Context, Result};
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Behavioral options shared by programmatic and CLI edit entry points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditOptions {
    /// When `true`, never reads stdin; ambiguous queries and suggestions fail/proceed non-interactively.
    pub no_prompt: bool,
    /// When `true`, regenerates affected `catalog.html` files; when `false`, returns dirty roots only.
    pub refresh_catalog: bool,
    /// When `true`, applies species/validation edits to all frames sharing the target burst.
    pub propagate_burst: bool,
}

impl Default for EditOptions {
    fn default() -> Self {
        Self {
            no_prompt: false,
            refresh_catalog: true,
            propagate_burst: false,
        }
    }
}

/// Snapshot capturing previous DB and filesystem state so an edit can be reverted safely.
#[derive(Debug, Clone)]
pub struct BundleUndoEntry {
    /// Unique identifier of the edited bundle.
    pub bundle_id: String,
    /// Decision recorded before the edit.
    pub previous_decision: BundleDecision,
    /// Category string recorded before the edit.
    pub previous_category: String,
    /// Subject slug recorded before the edit.
    pub previous_species_slug: String,
    /// Resolved on-disk primary file path before the edit.
    pub previous_primary_path: PathBuf,
    /// Resolved on-disk primary file path after the edit.
    pub new_primary_path: PathBuf,
    /// Inode of `new_primary_path` captured immediately after the edit.
    pub new_primary_inode: u64,
    /// Authoritative child manifest path when edited through a parent rollup.
    pub child_manifest_path: Option<PathBuf>,
    /// Operating root of the owning child manifest, if any.
    pub child_operating_root: Option<PathBuf>,
    /// Organization mode of the owning child manifest, if any.
    pub child_mode: Option<OrganizationMode>,
    /// Parent (or standalone) manifest path.
    pub parent_manifest_path: Option<PathBuf>,
    /// Parent (or standalone) operating root.
    pub parent_operating_root: Option<PathBuf>,
    /// Parent (or standalone) organization mode.
    pub parent_mode: Option<OrganizationMode>,
    /// Pre-edit child `AssetBundle` snapshot used to restore child `bundle_json` on undo/rollback.
    pub previous_child_bundle: Option<AssetBundle>,
    /// Pre-edit parent `AssetBundle` snapshot used to restore `bundle_json` on undo/rollback.
    pub previous_parent_bundle: Option<AssetBundle>,
    /// Pre-edit parent decision snapshot for rolled-up edits where parent and child diverged.
    pub previous_parent_decision: Option<BundleDecision>,
    /// Pre-edit parent category string for rolled-up edits where parent and child diverged.
    pub previous_parent_category: Option<String>,
    /// Pre-edit parent subject slug for rolled-up edits where parent and child diverged.
    pub previous_parent_species_slug: Option<String>,
    /// Pre-edit directory holding parent-mirrored hierarchy hardlinks, if any.
    pub previous_parent_hardlink_dir: Option<PathBuf>,
}

impl BundleUndoEntry {
    fn parent_restore_state(&self) -> (&BundleDecision, &str, &str) {
        (
            self.previous_parent_decision
                .as_ref()
                .unwrap_or(&self.previous_decision),
            self.previous_parent_category
                .as_deref()
                .unwrap_or(&self.previous_category),
            self.previous_parent_species_slug
                .as_deref()
                .unwrap_or(&self.previous_species_slug),
        )
    }
}

/// Result returned by extended correction and validation APIs.
#[derive(Debug, Clone)]
pub struct EditOutcome {
    /// Updated `(BundleDecision, AssetBundle)` pairs.
    pub updated: Vec<(BundleDecision, AssetBundle)>,
    /// Undo snapshots captured in application order.
    pub undo_entries: Vec<BundleUndoEntry>,
    /// Deduplicated catalog roots whose `catalog.html` was modified or needs regeneration.
    pub dirty_catalog_roots: Vec<PathBuf>,
}

/// Snapshot capturing previous directory or bundle location state for undo.
#[derive(Debug, Clone)]
pub struct LocationUndoEntry {
    /// Directory key in the parent/standalone manifest when editing a directory location.
    pub directory_key: Option<String>,
    /// Target `bundle_id` when editing a single-bundle location.
    pub bundle_id: Option<String>,
    /// Previous location stored in the authoritative child manifest (or standalone manifest).
    pub previous_location: Option<ResolvedLocation>,
    /// Previous location stored in the parent manifest.
    pub parent_previous_location: Option<ResolvedLocation>,
    /// Owning child manifest path, if edited through a parent rollup.
    pub child_manifest_path: Option<PathBuf>,
    /// Child-local directory key when overriding a directory inside a child manifest.
    pub child_directory_key: Option<String>,
    /// Parent (or standalone) manifest path.
    pub parent_manifest_path: Option<PathBuf>,
}

/// Outcome of [`apply_location_ext`]: confirmation summary, optional written catalog path,
/// dirty catalog roots, and undo snapshot.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct LocationOutcome {
    /// User-facing confirmation naming the subject, resolved place, and region.
    pub summary: String,
    /// Catalog regenerated for a per-photo update, if the project directory exists and refresh was enabled.
    pub catalog_path: Option<PathBuf>,
    /// Deduplicated catalog roots affected by this location edit.
    pub dirty_catalog_roots: Vec<PathBuf>,
    /// Undo snapshot capturing previous child/parent location state.
    pub location_undo: Option<LocationUndoEntry>,
}

/// One failed entry from a structured undo revert attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoRevertFailure {
    /// Zero-based index of the failed entry within the input slice.
    pub entry_index: usize,
    /// Human-readable label and error chain for the failed entry.
    pub message: String,
}

/// Structured outcome of attempting to revert a batch of undo entries.
///
/// Every entry is attempted even when an earlier entry fails, so callers can distinguish
/// complete success, partial rollback, and complete failure while preserving dirty roots for
/// the entries that actually changed on disk or in SQLite.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UndoRevertReport {
    /// Deduplicated catalog roots whose disk or SQLite state was mutated, including manifests
    /// partially mutated by an entry that later failed.
    pub dirty_roots: Vec<PathBuf>,
    /// Zero-based indices of entries that reverted successfully (ascending order).
    pub reverted_indices: Vec<usize>,
    /// Failures collected for entries that could not be reverted.
    pub failures: Vec<UndoRevertFailure>,
}

impl UndoRevertReport {
    /// Returns `true` when every attempted entry reverted without error.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.failures.is_empty()
    }

    /// Returns `true` when at least one entry reverted and at least one failed.
    #[must_use]
    pub fn is_partial(&self) -> bool {
        !self.reverted_indices.is_empty() && !self.failures.is_empty()
    }

    /// Returns the number of entries reverted successfully.
    #[must_use]
    pub fn reverted_count(&self) -> usize {
        self.reverted_indices.len()
    }

    /// Returns the total number of attempted entries.
    #[must_use]
    pub fn attempted_count(&self) -> usize {
        self.reverted_indices.len() + self.failures.len()
    }

    /// Formats all failures into one error message.
    #[must_use]
    pub fn error_message(&self) -> String {
        self.failures
            .iter()
            .map(|failure| failure.message.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    }
}

#[derive(Debug, Clone)]
enum EditAction<'a> {
    Correct {
        resolution: &'a ClassificationResolution,
    },
    Validate,
}

struct VerifiedChild {
    child_sync: ChildSyncRecord,
    manifest_path: PathBuf,
    operating_root: PathBuf,
    mode: OrganizationMode,
    db: ManifestDb,
    decision: BundleDecision,
    bundle: AssetBundle,
}

struct PreparedTarget {
    parent_decision: BundleDecision,
    parent_bundle: AssetBundle,
    child: Option<VerifiedChild>,
}

fn push_unique_root(roots: &mut Vec<PathBuf>, root: PathBuf) {
    if root.as_os_str().is_empty() {
        return;
    }
    if !roots.iter().any(|existing| existing == &root) {
        roots.push(root);
    }
}

fn resolve_parent_manifest_path(db: &ManifestDb, explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        if !p.as_os_str().is_empty() {
            return Some(p.to_path_buf());
        }
    }
    db.database_file_path()
}

fn resolve_child_manifest_path(
    parent_manifest_path: Option<&Path>,
    child_sync: &ChildSyncRecord,
) -> PathBuf {
    let raw = PathBuf::from(&child_sync.manifest_path);
    if raw.is_absolute() {
        return raw;
    }
    if let Some(parent_db) = parent_manifest_path {
        let parent_root = resolve_operating_root(parent_db);
        let candidate = parent_root.join(&raw);
        if candidate.exists() {
            return candidate;
        }
    }
    raw
}

fn open_verified_child_db(
    child_path: &Path,
    parent_path: Option<&Path>,
    child_rel_path: &str,
) -> Result<ManifestDb> {
    let parent_desc = parent_path.map_or_else(
        || "<unknown parent manifest>".to_string(),
        |p| p.display().to_string(),
    );
    if !child_path.exists() {
        return Err(anyhow!(
            "Owning child manifest '{}' (child '{}') for parent '{}' does not exist; aborting without mutating parent.",
            child_path.display(),
            child_rel_path,
            parent_desc
        ));
    }
    let child_db = ManifestDb::open(child_path).with_context(|| {
        format!(
            "Failed to open owning child manifest '{}' (child '{}') for parent '{}'; aborting without mutating parent",
            child_path.display(),
            child_rel_path,
            parent_desc
        )
    })?;
    // Force a lightweight read to detect corrupted SQLite headers immediately.
    let _ = child_db.get_latest_run_id().with_context(|| {
        format!(
            "Owning child manifest '{}' (child '{}') for parent '{}' is unreadable or corrupt; aborting without mutating parent",
            child_path.display(),
            child_rel_path,
            parent_desc
        )
    })?;
    Ok(child_db)
}

fn resolve_current_primary_on_disk(
    db: &ManifestDb,
    bundle: &AssetBundle,
    decision: &BundleDecision,
    mode: OrganizationMode,
    operating_root: &Path,
    canonical_root: Option<&Path>,
) -> PathBuf {
    let mut working = bundle.clone();
    if mode != OrganizationMode::HierarchicalHardlinkHierarchy {
        rebase_bundle_to_operating_root(&mut working, operating_root, canonical_root);
    }
    match mode {
        OrganizationMode::InPlace => working.primary_image,
        OrganizationMode::InPlaceRename => {
            let ops = db
                .get_bundle_operations(&working.bundle_id)
                .unwrap_or_default();
            let (primary, _, _) = resolve_rebased_inplace_bundle_paths(
                &working,
                &ops,
                operating_root,
                canonical_root,
            );
            primary
        }
        OrganizationMode::HierarchicalHardlinkHierarchy => {
            let ops = db
                .get_bundle_operations(&working.bundle_id)
                .unwrap_or_default();
            resolve_rebased_hierarchy_dest(
                &ops,
                &working.primary_image,
                operating_root,
                canonical_root,
                decision,
            )
            .unwrap_or(working.primary_image)
        }
    }
}

fn build_prepared_targets(
    db: &ManifestDb,
    parent_manifest_path: Option<&Path>,
    parent_mode: OrganizationMode,
    bundles_to_update: Vec<(BundleDecision, AssetBundle)>,
) -> Result<Vec<PreparedTarget>> {
    let has_children = !db.get_child_sync_records()?.is_empty();
    let mut prepared = Vec::with_capacity(bundles_to_update.len());

    for (parent_decision, parent_bundle) in bundles_to_update {
        let child = if has_children {
            if let Some(child_sync) = db.find_owning_child_for_bundle(&parent_bundle)? {
                let manifest_path = resolve_child_manifest_path(parent_manifest_path, &child_sync);
                let child_db = open_verified_child_db(
                    &manifest_path,
                    parent_manifest_path,
                    &child_sync.child_rel_path,
                )?;
                let (child_decision, child_bundle) = child_db
                    .get_bundle_by_id(&parent_bundle.bundle_id)?
                    .ok_or_else(|| {
                        let parent_desc = parent_manifest_path.map_or_else(
                            || "<unknown parent manifest>".to_string(),
                            |p| p.display().to_string(),
                        );
                        anyhow!(
                            "Bundle '{}' is missing from owning child manifest '{}' (parent '{}'); aborting without mutating parent.",
                            parent_bundle.bundle_id,
                            manifest_path.display(),
                            parent_desc
                        )
                    })?;
                let child_mode = child_db.get_latest_run_mode()?.unwrap_or(parent_mode);
                let operating_root = resolve_operating_root(&manifest_path);
                Some(VerifiedChild {
                    child_sync,
                    manifest_path,
                    operating_root,
                    mode: child_mode,
                    db: child_db,
                    decision: child_decision,
                    bundle: child_bundle,
                })
            } else {
                None
            }
        } else {
            None
        };
        prepared.push(PreparedTarget {
            parent_decision,
            parent_bundle,
            child,
        });
    }

    Ok(prepared)
}

struct ParentMirrorCtx<'a> {
    db: &'a ManifestDb,
    operating_root: &'a Path,
    mode: OrganizationMode,
    input_root: Option<&'a Path>,
}

struct ChildMirrorSource<'a> {
    db: &'a ManifestDb,
    operating_root: &'a Path,
    canonical_root: Option<&'a Path>,
    mode: OrganizationMode,
    updated_decision: &'a BundleDecision,
    updated_bundle: &'a AssetBundle,
}

fn mirror_edit_into_parent(
    parent: &ParentMirrorCtx<'_>,
    parent_bundle: &mut AssetBundle,
    parent_decision: &mut BundleDecision,
    child: &ChildMirrorSource<'_>,
    old_dirs_to_prune: &mut HashSet<PathBuf>,
) -> Result<()> {
    let category = child.updated_decision.category().as_str();
    let slug = child.updated_decision.assigned_species_slug();
    let tier = child.updated_decision.routing_tier;
    let conf = child.updated_decision.final_confidence;
    let review_state = child.updated_decision.review_state;

    parent_decision.classification = child.updated_decision.classification.clone();
    parent_decision.routing_tier = tier;
    parent_decision.final_confidence = conf;
    parent_decision.is_user_override = child.updated_decision.has_user_override();
    parent_decision.review_state = review_state;

    // Relocate parent hierarchy hardlink ops if the parent manifest tracks its own links.
    if parent.mode == OrganizationMode::HierarchicalHardlinkHierarchy
        && parent.operating_root.exists()
    {
        let parent_ops = parent.db.get_bundle_operations(&parent_bundle.bundle_id)?;
        let has_parent_hardlinks = parent_ops
            .iter()
            .any(|op| op.operation_type == "hardlink" && op.status == "linked");
        if has_parent_hardlinks {
            let can_parent_root = fs::canonicalize(parent.operating_root).ok();
            let eff_parent_root = can_parent_root.as_deref().unwrap_or(parent.operating_root);
            let target_dir = build_output_destination_path(eff_parent_root, category, slug, tier);
            fs::create_dir_all(&target_dir).with_context(|| {
                format!(
                    "Failed to create parent target directory: {}",
                    target_dir.display()
                )
            })?;
            let storage_root = parent.input_root.unwrap_or(parent.operating_root);
            let storage_backend = detect_storage_backend(storage_root);
            let ctx = RelocateContext {
                target_dir: &target_dir,
                normalized_category: category,
                operating_root: parent.operating_root,
                canonical_root: can_parent_root.as_deref(),
                db: parent.db,
                storage_backend: storage_backend.as_ref(),
                was_dataless: false,
            };
            relocate_bundle_hardlinks(parent_bundle, parent_decision, &ctx, old_dirs_to_prune)?;
        }
    }

    parent.db.update_bundle_override_with_category(
        &parent_bundle.bundle_id,
        category,
        slug,
        tier,
        conf,
        review_state,
    )?;

    // Only update parent bundle_json paths for in-place-rename (never replace source path with a hardlink dest).
    if child.mode == OrganizationMode::InPlaceRename {
        let child_ops = child
            .db
            .get_bundle_operations(&child.updated_bundle.bundle_id)?;
        let (renamed_primary, renamed_comps, renamed_scs) = resolve_rebased_inplace_bundle_paths(
            child.updated_bundle,
            &child_ops,
            child.operating_root,
            child.canonical_root,
        );
        if parent_bundle.primary_image != renamed_primary
            || parent_bundle.companion_images != renamed_comps
            || parent_bundle.sidecar_files != renamed_scs
        {
            parent_bundle.primary_image = renamed_primary;
            parent_bundle.companion_images = renamed_comps;
            parent_bundle.sidecar_files = renamed_scs;
            parent
                .db
                .update_bundle_json(&parent_bundle.bundle_id, parent_bundle)?;
        }
    }

    Ok(())
}

fn ensure_compat_symlink(operating_root: &Path, tier: RoutingTier) {
    if tier == RoutingTier::NoBirdDetected {
        let legacy_symlink = operating_root.join(RoutingTier::DIR_NO_BIRD_DETECTED);
        if !legacy_symlink.exists() && fs::symlink_metadata(&legacy_symlink).is_err() {
            let _ =
                std::os::unix::fs::symlink(RoutingTier::DIR_NO_SUBJECT_DETECTED, &legacy_symlink);
        }
    }
}

fn revert_failed_parent_sync_entry(entry: &BundleUndoEntry) -> Result<()> {
    let mut errors: Vec<String> = Vec::new();

    if let Some(child_path) = &entry.child_manifest_path {
        match ManifestDb::open(child_path) {
            Ok(child_db) => {
                let child_mode = entry.child_mode.unwrap_or(OrganizationMode::InPlace);
                let child_root = entry
                    .child_operating_root
                    .clone()
                    .unwrap_or_else(|| resolve_operating_root(child_path));

                match child_mode {
                    OrganizationMode::InPlaceRename => {
                        if let Err(err) =
                            revert_inplace_rename_entry(&child_db, entry, &mut Vec::new(), None)
                        {
                            errors.push(format!(
                                "child disk revert (in-place rename) failed: {err:#}"
                            ));
                        }
                    }
                    OrganizationMode::HierarchicalHardlinkHierarchy => {
                        if let Err(err) = revert_hierarchy_entry(
                            &child_db,
                            entry,
                            &child_root,
                            &mut Vec::new(),
                            None,
                        ) {
                            errors.push(format!("child disk revert (hierarchy) failed: {err:#}"));
                        }
                    }
                    OrganizationMode::InPlace => {}
                }

                if let Err(err) = child_db.restore_bundle_decision_state(
                    &entry.bundle_id,
                    &entry.previous_category,
                    &entry.previous_species_slug,
                    &entry.previous_decision,
                ) {
                    errors.push(format!("child manifest decision restore failed: {err:#}"));
                }
                if let Some(prev_child_bundle) = &entry.previous_child_bundle {
                    if let Err(err) =
                        child_db.update_bundle_json(&entry.bundle_id, prev_child_bundle)
                    {
                        errors.push(format!(
                            "child manifest bundle_json restore failed: {err:#}"
                        ));
                    }
                }
            }
            Err(err) => errors.push(format!(
                "failed to open child manifest '{}' for rollback: {err:#}",
                child_path.display()
            )),
        }
    }

    if let Some(parent_path) = &entry.parent_manifest_path {
        match ManifestDb::open(parent_path) {
            Ok(parent_db) => {
                let parent_mode = entry.parent_mode.unwrap_or(OrganizationMode::InPlace);
                let parent_root = entry
                    .parent_operating_root
                    .clone()
                    .unwrap_or_else(|| resolve_operating_root(parent_path));

                if parent_mode == OrganizationMode::HierarchicalHardlinkHierarchy {
                    if let Err(err) = revert_parent_mirrored_hardlinks(
                        &parent_db,
                        &parent_root,
                        entry,
                        &mut Vec::new(),
                        None,
                    ) {
                        errors.push(format!("parent hardlink revert failed: {err:#}"));
                    }
                }

                let (parent_decision, parent_category, parent_species_slug) =
                    entry.parent_restore_state();
                if let Err(err) = parent_db.restore_bundle_decision_state(
                    &entry.bundle_id,
                    parent_category,
                    parent_species_slug,
                    parent_decision,
                ) {
                    errors.push(format!("parent manifest decision restore failed: {err:#}"));
                }
                if let Some(prev_parent_bundle) = &entry.previous_parent_bundle {
                    if let Err(err) =
                        parent_db.update_bundle_json(&entry.bundle_id, prev_parent_bundle)
                    {
                        errors.push(format!(
                            "parent manifest bundle_json restore failed: {err:#}"
                        ));
                    }
                }
            }
            Err(err) => errors.push(format!(
                "failed to open parent manifest '{}' for rollback: {err:#}",
                parent_path.display()
            )),
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(anyhow!(errors.join("; ")))
    }
}

fn rollback_after_parent_sync_failure(
    undo_entries: &[BundleUndoEntry],
    child_manifest: Option<&Path>,
    parent_manifest: Option<&Path>,
    parent_err: &anyhow::Error,
) -> anyhow::Error {
    let child_desc = child_manifest
        .or_else(|| {
            undo_entries
                .last()
                .and_then(|entry| entry.child_manifest_path.as_deref())
        })
        .map_or_else(|| "<none>".to_string(), |p| p.display().to_string());
    let parent_desc = parent_manifest
        .or_else(|| {
            undo_entries
                .last()
                .and_then(|entry| entry.parent_manifest_path.as_deref())
        })
        .map_or_else(
            || "<unknown parent manifest>".to_string(),
            |p| p.display().to_string(),
        );

    let Some((failing_entry, earlier_entries)) = undo_entries.split_last() else {
        return anyhow!("Failed to sync edit into parent manifest '{parent_desc}': {parent_err}");
    };

    let mut rollback_errors: Vec<String> = Vec::new();
    if let Err(err) = revert_failed_parent_sync_entry(failing_entry) {
        rollback_errors.push(format!(
            "failing target '{}' rollback failed: {err:#}",
            failing_entry.bundle_id
        ));
    }
    if !earlier_entries.is_empty() {
        if let Err(err) = revert_edit_undo_entries(earlier_entries) {
            rollback_errors.push(format!("earlier burst entries rollback failed: {err:#}"));
        }
    }

    if rollback_errors.is_empty() {
        anyhow!(
            "Failed to sync edit into parent manifest '{parent_desc}' (rolled back child manifest '{child_desc}'): {parent_err}"
        )
    } else {
        anyhow!(
            "CRITICAL: Failed to sync edit into parent manifest '{parent_desc}' ({parent_err}); rollback failed for child manifest '{child_desc}': {}",
            rollback_errors.join("; ")
        )
    }
}

fn rollback_after_partial_burst_failure(
    undo_entries: &[BundleUndoEntry],
    failed_bundle_id: &str,
    err: &anyhow::Error,
) -> anyhow::Error {
    if undo_entries.is_empty() {
        return anyhow!("Failed to edit bundle '{failed_bundle_id}': {err}");
    }
    match revert_edit_undo_entries(undo_entries) {
        Ok(_) => anyhow!(
            "Failed to edit bundle '{failed_bundle_id}' (rolled back {} earlier bundle(s)): {err}",
            undo_entries.len()
        ),
        Err(rb_err) => anyhow!(
            "CRITICAL: Failed to edit bundle '{failed_bundle_id}' ({err}) AND failed to roll back {} earlier bundle(s) ({rb_err})",
            undo_entries.len()
        ),
    }
}

fn run_edit_action(
    db: &ManifestDb,
    operating_root: &Path,
    mode: OrganizationMode,
    file_query: &str,
    input_root: Option<&Path>,
    action: &EditAction<'_>,
    opts: EditOptions,
) -> Result<EditOutcome> {
    let default_root = PathBuf::from(".");
    let operating_root = if operating_root.as_os_str().is_empty() {
        &default_root
    } else {
        operating_root
    };
    let verb = match action {
        EditAction::Correct { .. } => "Reclassify",
        EditAction::Validate => "Validate",
    };
    let bundles_to_update = resolve_target_bundles_for_action_with_prompt(
        db,
        file_query,
        opts.propagate_burst,
        verb,
        !opts.no_prompt,
    )?;

    let parent_manifest_path = resolve_parent_manifest_path(db, None);
    let prepared =
        build_prepared_targets(db, parent_manifest_path.as_deref(), mode, bundles_to_update)?;

    let mut updated = Vec::with_capacity(prepared.len());
    let mut undo_entries = Vec::with_capacity(prepared.len());
    let mut dirty_catalog_roots = Vec::new();
    let mut child_dirs_to_prune: Vec<(PathBuf, HashSet<PathBuf>)> = Vec::new();
    let mut parent_dirs_to_prune = HashSet::new();
    let mut child_catalog_targets: Vec<(PathBuf, PathBuf, OrganizationMode)> = Vec::new();

    for target in prepared {
        let mut parent_decision = target.parent_decision;
        let mut parent_bundle = target.parent_bundle;

        if let Some(child) = target.child {
            let can_child_root = fs::canonicalize(&child.operating_root).ok();
            let prev_category = child.decision.category().as_str().to_string();
            let prev_slug = child.decision.assigned_species_slug().to_string();
            let prev_primary = resolve_current_primary_on_disk(
                &child.db,
                &child.bundle,
                &child.decision,
                child.mode,
                &child.operating_root,
                can_child_root.as_deref(),
            );
            let child_input_root = input_root.map(|p| p.join(&child.child_sync.child_rel_path));
            let mut local_prune = HashSet::new();

            let child_edit_res = match action {
                EditAction::Correct { resolution } => apply_single_bundle_correction(
                    &child.db,
                    &child.operating_root,
                    child.mode,
                    child_input_root.as_deref(),
                    resolution,
                    child.decision.clone(),
                    child.bundle.clone(),
                    &mut local_prune,
                ),
                EditAction::Validate => apply_single_bundle_validation(
                    &child.db,
                    &child.operating_root,
                    child.mode,
                    child_input_root.as_deref(),
                    child.decision.clone(),
                    child.bundle.clone(),
                    &mut local_prune,
                ),
            };
            let (new_child_dec, new_child_bundle) = match child_edit_res {
                Ok(pair) => pair,
                Err(err) => {
                    return Err(rollback_after_partial_burst_failure(
                        &undo_entries,
                        &parent_bundle.bundle_id,
                        &err,
                    ));
                }
            };

            let new_primary = resolve_current_primary_on_disk(
                &child.db,
                &new_child_bundle,
                &new_child_dec,
                child.mode,
                &child.operating_root,
                can_child_root.as_deref(),
            );
            let new_inode = fs::metadata(&new_primary).map_or(0, |m| m.ino());
            let prev_child_bundle = child.bundle.clone();
            let prev_parent_bundle = parent_bundle.clone();
            let prev_parent_decision = parent_decision.clone();
            let prev_parent_category = parent_decision.category().as_str().to_string();
            let prev_parent_species_slug = parent_decision.assigned_species_slug().to_string();
            let prev_parent_hardlink_dir =
                if mode == OrganizationMode::HierarchicalHardlinkHierarchy {
                    let can_parent_root = fs::canonicalize(operating_root).ok();
                    db.get_bundle_operations(&parent_bundle.bundle_id)
                        .ok()
                        .and_then(|ops| {
                            ops.into_iter()
                                .find(|op| {
                                    op.operation_type == "hardlink"
                                        && op.status == "linked"
                                        && is_path_under_root(
                                            &op.dest_path,
                                            operating_root,
                                            can_parent_root.as_deref(),
                                        )
                                })
                                .and_then(|op| op.dest_path.parent().map(Path::to_path_buf))
                        })
                } else {
                    None
                };

            let entry = BundleUndoEntry {
                bundle_id: parent_bundle.bundle_id.clone(),
                previous_decision: child.decision,
                previous_category: prev_category,
                previous_species_slug: prev_slug,
                previous_primary_path: prev_primary,
                new_primary_path: new_primary,
                new_primary_inode: new_inode,
                child_manifest_path: Some(child.manifest_path.clone()),
                child_operating_root: Some(child.operating_root.clone()),
                child_mode: Some(child.mode),
                parent_manifest_path: parent_manifest_path.clone(),
                parent_operating_root: Some(operating_root.to_path_buf()),
                parent_mode: Some(mode),
                previous_child_bundle: Some(prev_child_bundle),
                previous_parent_bundle: Some(prev_parent_bundle),
                previous_parent_decision: Some(prev_parent_decision),
                previous_parent_category: Some(prev_parent_category),
                previous_parent_species_slug: Some(prev_parent_species_slug),
                previous_parent_hardlink_dir: prev_parent_hardlink_dir,
            };
            undo_entries.push(entry);

            let parent_ctx = ParentMirrorCtx {
                db,
                operating_root,
                mode,
                input_root,
            };
            let child_src = ChildMirrorSource {
                db: &child.db,
                operating_root: &child.operating_root,
                canonical_root: can_child_root.as_deref(),
                mode: child.mode,
                updated_decision: &new_child_dec,
                updated_bundle: &new_child_bundle,
            };
            if let Err(parent_err) = mirror_edit_into_parent(
                &parent_ctx,
                &mut parent_bundle,
                &mut parent_decision,
                &child_src,
                &mut parent_dirs_to_prune,
            ) {
                return Err(rollback_after_parent_sync_failure(
                    &undo_entries,
                    Some(&child.manifest_path),
                    parent_manifest_path.as_deref(),
                    &parent_err,
                ));
            }

            if child.mode == OrganizationMode::HierarchicalHardlinkHierarchy {
                ensure_compat_symlink(&child.operating_root, new_child_dec.routing_tier);
                child_dirs_to_prune.push((child.operating_root.clone(), local_prune));
            }
            push_unique_root(&mut dirty_catalog_roots, child.operating_root.clone());
            child_catalog_targets.push((child.manifest_path, child.operating_root, child.mode));
            let can_parent_root = fs::canonicalize(operating_root).ok();
            parent_bundle.primary_image = resolve_current_primary_on_disk(
                db,
                &parent_bundle,
                &parent_decision,
                mode,
                operating_root,
                can_parent_root.as_deref(),
            );
            updated.push((parent_decision, parent_bundle));
        } else {
            let can_root = fs::canonicalize(operating_root).ok();
            let prev_category = parent_decision.category().as_str().to_string();
            let prev_slug = parent_decision.assigned_species_slug().to_string();
            let prev_primary = resolve_current_primary_on_disk(
                db,
                &parent_bundle,
                &parent_decision,
                mode,
                operating_root,
                can_root.as_deref(),
            );

            let standalone_edit_res = match action {
                EditAction::Correct { resolution } => apply_single_bundle_correction(
                    db,
                    operating_root,
                    mode,
                    input_root,
                    resolution,
                    parent_decision.clone(),
                    parent_bundle.clone(),
                    &mut parent_dirs_to_prune,
                ),
                EditAction::Validate => apply_single_bundle_validation(
                    db,
                    operating_root,
                    mode,
                    input_root,
                    parent_decision.clone(),
                    parent_bundle.clone(),
                    &mut parent_dirs_to_prune,
                ),
            };
            let (new_dec, mut new_bundle) = match standalone_edit_res {
                Ok(pair) => pair,
                Err(err) => {
                    return Err(rollback_after_partial_burst_failure(
                        &undo_entries,
                        &parent_bundle.bundle_id,
                        &err,
                    ));
                }
            };

            let new_primary = resolve_current_primary_on_disk(
                db,
                &new_bundle,
                &new_dec,
                mode,
                operating_root,
                can_root.as_deref(),
            );
            let new_inode = fs::metadata(&new_primary).map_or(0, |m| m.ino());

            undo_entries.push(BundleUndoEntry {
                bundle_id: new_bundle.bundle_id.clone(),
                previous_decision: parent_decision,
                previous_category: prev_category,
                previous_species_slug: prev_slug,
                previous_primary_path: prev_primary,
                new_primary_path: new_primary.clone(),
                new_primary_inode: new_inode,
                child_manifest_path: None,
                child_operating_root: None,
                child_mode: None,
                parent_manifest_path: parent_manifest_path.clone(),
                parent_operating_root: Some(operating_root.to_path_buf()),
                parent_mode: Some(mode),
                previous_child_bundle: None,
                previous_parent_bundle: Some(parent_bundle),
                previous_parent_decision: None,
                previous_parent_category: None,
                previous_parent_species_slug: None,
                previous_parent_hardlink_dir: None,
            });
            new_bundle.primary_image = new_primary;
            updated.push((new_dec, new_bundle));
        }
    }

    push_unique_root(&mut dirty_catalog_roots, operating_root.to_path_buf());

    for (child_root, prune_set) in child_dirs_to_prune {
        prune_empty_hierarchy_dirs(&child_root, prune_set);
    }
    if mode == OrganizationMode::HierarchicalHardlinkHierarchy {
        prune_empty_hierarchy_dirs(operating_root, parent_dirs_to_prune);
    }

    if opts.refresh_catalog {
        let mut refreshed_children = HashSet::new();
        for (child_db_path, child_root, child_mode) in child_catalog_targets {
            if child_root.exists() && refreshed_children.insert(child_root.clone()) {
                if let Ok(child_db) = ManifestDb::open(&child_db_path) {
                    let trip_name = child_root.file_name().and_then(|n| n.to_str());
                    if let Err(err) = crate::organizer::regenerate_catalog_from_manifest(
                        &child_db,
                        &child_root,
                        trip_name,
                        Some(child_mode),
                    ) {
                        eprintln!(
                            "[WARN] Failed to refresh child catalog '{}': {err}",
                            child_root.display()
                        );
                    }
                }
            }
        }
        if operating_root.exists() {
            let trip_name = input_root
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str());
            if let Err(err) = crate::organizer::regenerate_catalog_from_manifest(
                db,
                operating_root,
                trip_name,
                Some(mode),
            ) {
                eprintln!("[WARN] Failed to refresh catalog.html: {err}");
            }
        }
    }

    Ok(EditOutcome {
        updated,
        undo_entries,
        dirty_catalog_roots,
    })
}

/// Applies a species/category correction with parent-rollup write-through, deferred HTML control,
/// non-interactive guarding, and undo snapshot capture.
///
/// # Errors
/// Returns an error if the target query is empty/ambiguous, an owning child manifest is missing
/// or unreadable, DB/filesystem updates fail, or parent sync fails.
#[allow(clippy::too_many_arguments)]
pub fn apply_bundle_correction_ext(
    db: &ManifestDb,
    operating_root: &Path,
    mode: OrganizationMode,
    file_query: &str,
    category: &str,
    new_species: &str,
    input_root: Option<&Path>,
    opts: EditOptions,
) -> Result<EditOutcome> {
    let resolution =
        resolve_species_and_category_with_prompt(new_species, category, !opts.no_prompt)?;
    run_edit_action(
        db,
        operating_root,
        mode,
        file_query,
        input_root,
        &EditAction::Correct {
            resolution: &resolution,
        },
        opts,
    )
}

/// Validates a bundle's existing AI classification as human-approved with parent-rollup
/// write-through, deferred HTML control, non-interactive guarding, and undo snapshot capture.
///
/// # Errors
/// Returns an error if the target query is empty/ambiguous, an owning child manifest is missing
/// or unreadable, or DB/filesystem updates fail.
pub fn apply_bundle_validation_ext(
    db: &ManifestDb,
    operating_root: &Path,
    mode: OrganizationMode,
    file_query: &str,
    input_root: Option<&Path>,
    opts: EditOptions,
) -> Result<EditOutcome> {
    run_edit_action(
        db,
        operating_root,
        mode,
        file_query,
        input_root,
        &EditAction::Validate,
        opts,
    )
}

fn find_owning_child_for_dir_key(
    db: &ManifestDb,
    directory_key: &str,
) -> Result<Option<(ChildSyncRecord, String)>> {
    let key_path = Path::new(directory_key);
    let key_clean = key_path.strip_prefix(".").unwrap_or(key_path);
    if key_clean.as_os_str().is_empty() {
        return Ok(None);
    }
    let syncs = db.get_child_sync_records()?;
    let mut best: Option<(usize, ChildSyncRecord, String)> = None;
    for rec in syncs {
        let child_path = Path::new(&rec.child_rel_path);
        let child_clean = child_path.strip_prefix(".").unwrap_or(child_path);
        if child_clean.as_os_str().is_empty() {
            continue;
        }
        if key_clean == child_clean {
            let depth = child_clean.components().count();
            if best.as_ref().is_none_or(|(d, _, _)| depth > *d) {
                best = Some((depth, rec, ".".to_string()));
            }
        } else if let Ok(tail) = key_clean.strip_prefix(child_clean) {
            let depth = child_clean.components().count();
            let tail_str = tail.to_string_lossy().to_string();
            let child_key = if tail_str.is_empty() {
                ".".to_string()
            } else {
                tail_str
            };
            if best.as_ref().is_none_or(|(d, _, _)| depth > *d) {
                best = Some((depth, rec, child_key));
            }
        }
    }
    Ok(best.map(|(_, rec, child_key)| (rec, child_key)))
}

fn restore_bundle_location(
    db: &ManifestDb,
    bundle_id: &str,
    previous: Option<&ResolvedLocation>,
) -> Result<()> {
    match previous {
        Some(loc) => db.set_bundle_location(bundle_id, loc),
        None => db.delete_bundle_location(bundle_id),
    }
}

fn restore_directory_location(
    db: &ManifestDb,
    path_key: &str,
    previous: Option<&ResolvedLocation>,
) -> Result<()> {
    match previous {
        Some(loc) => db.set_directory_location(path_key, loc),
        None => db.delete_directory_location(path_key),
    }
}

fn location_undo_entry_label(entry: &LocationUndoEntry) -> String {
    if let Some(bundle_id) = &entry.bundle_id {
        return format!("bundle '{bundle_id}'");
    }
    if let Some(directory_key) = &entry.directory_key {
        return format!("directory '{directory_key}'");
    }
    if let Some(child_directory_key) = &entry.child_directory_key {
        return format!("child directory '{child_directory_key}'");
    }
    "unknown target".to_string()
}

fn restore_location_override_in_manifest(
    db: &ManifestDb,
    bundle_id: Option<&str>,
    directory_key: Option<&str>,
    previous: Option<&ResolvedLocation>,
    manifest_label: &str,
) -> Result<()> {
    match (bundle_id, directory_key) {
        (Some(bundle_id), None) => restore_bundle_location(db, bundle_id, previous)
            .with_context(|| {
                format!(
                    "Failed to restore location for bundle '{bundle_id}' in {manifest_label}"
                )
            }),
        (None, Some(directory_key)) => restore_directory_location(db, directory_key, previous)
            .with_context(|| {
                format!(
                    "Failed to restore location for directory '{directory_key}' in {manifest_label}"
                )
            }),
        (Some(bundle_id), Some(directory_key)) => Err(anyhow!(
            "Ambiguous location undo target for {manifest_label}: bundle '{bundle_id}' and directory '{directory_key}' are both set"
        )),
        (None, None) => Err(anyhow!(
            "Location undo target for {manifest_label} has neither bundle_id nor directory key"
        )),
    }
}

fn open_manifest_for_location_undo(path: &Path, manifest_label: &str) -> Result<ManifestDb> {
    if !path.exists() {
        return Err(anyhow!(
            "Failed to open {manifest_label}: manifest does not exist"
        ));
    }
    ManifestDb::open(path).with_context(|| format!("Failed to open {manifest_label}"))
}

fn revert_single_location_entry(
    entry: &LocationUndoEntry,
    dirty_roots: &mut Vec<PathBuf>,
) -> Result<()> {
    let mut errors = Vec::new();
    if let Some(child_path) = &entry.child_manifest_path {
        let child_label = format!("child manifest '{}'", child_path.display());
        match open_manifest_for_location_undo(child_path, &child_label) {
            Ok(child_db) => {
                match restore_location_override_in_manifest(
                    &child_db,
                    entry.bundle_id.as_deref(),
                    entry.child_directory_key.as_deref(),
                    entry.previous_location.as_ref(),
                    &child_label,
                ) {
                    Ok(()) => push_unique_root(dirty_roots, resolve_operating_root(child_path)),
                    Err(err) => errors.push(format!("{err:#}")),
                }
            }
            Err(err) => errors.push(format!("{err:#}")),
        }
        if let Some(parent_path) = &entry.parent_manifest_path {
            let parent_label = format!("parent manifest '{}'", parent_path.display());
            match open_manifest_for_location_undo(parent_path, &parent_label) {
                Ok(parent_db) => {
                    match restore_location_override_in_manifest(
                        &parent_db,
                        entry.bundle_id.as_deref(),
                        entry.directory_key.as_deref(),
                        entry.parent_previous_location.as_ref(),
                        &parent_label,
                    ) {
                        Ok(()) => {
                            push_unique_root(dirty_roots, resolve_operating_root(parent_path));
                        }
                        Err(err) => errors.push(format!("{err:#}")),
                    }
                }
                Err(err) => errors.push(format!("{err:#}")),
            }
        }
    } else if let Some(parent_path) = &entry.parent_manifest_path {
        let parent_label = format!("manifest '{}'", parent_path.display());
        match open_manifest_for_location_undo(parent_path, &parent_label) {
            Ok(parent_db) => {
                let previous = entry.previous_location.as_ref();
                match restore_location_override_in_manifest(
                    &parent_db,
                    entry.bundle_id.as_deref(),
                    entry.directory_key.as_deref(),
                    previous,
                    &parent_label,
                ) {
                    Ok(()) => push_unique_root(dirty_roots, resolve_operating_root(parent_path)),
                    Err(err) => errors.push(format!("{err:#}")),
                }
            }
            Err(err) => errors.push(format!("{err:#}")),
        }
    } else {
        errors.push("Location undo entry has no manifest path".to_string());
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(anyhow!(errors.join("; ")))
    }
}

/// Reverts previously captured [`LocationUndoEntry`] snapshots in reverse order.
///
/// Child rollup entries restore the authoritative child manifest and then the mirrored parent
/// override. Standalone entries restore once on their owning manifest. Every entry is attempted
/// even when an earlier one fails, and failures are aggregated into the returned error.
///
/// # Returns
/// Deduplicated list of catalog roots affected by the rollback.
///
/// # Errors
/// Returns an error if any manifest cannot be opened or updated, or if an entry lacks a target
/// or manifest path.
pub fn revert_location_entries(entries: &[LocationUndoEntry]) -> Result<Vec<PathBuf>> {
    let report = revert_location_entries_report(entries);
    if report.is_success() {
        Ok(report.dirty_roots)
    } else {
        Err(anyhow!(report.error_message()))
    }
}

/// Reverts previously captured [`LocationUndoEntry`] snapshots in reverse order and returns
/// structured partial-failure details.
///
/// Failed entries are reported in [`UndoRevertReport::failures`] with their input indices; dirty
/// roots recorded for successful (or partially applied) entries are always returned so callers
/// can refresh catalogs for state that actually changed.
#[must_use]
pub fn revert_location_entries_report(entries: &[LocationUndoEntry]) -> UndoRevertReport {
    let mut report = UndoRevertReport::default();
    for (index, entry) in entries.iter().enumerate().rev() {
        match revert_single_location_entry(entry, &mut report.dirty_roots) {
            Ok(()) => report.reverted_indices.push(index),
            Err(err) => report.failures.push(UndoRevertFailure {
                entry_index: index,
                message: format!("{}: {err:#}", location_undo_entry_label(entry)),
            }),
        }
    }
    report.reverted_indices.sort_unstable();
    report
}

fn infer_bundle_project_root(bundle: &AssetBundle) -> Option<PathBuf> {
    if let Some(rel) = &bundle.relative_path {
        let depth = rel.components().count();
        let mut cur = Some(bundle.primary_image.as_path());
        for _ in 0..depth {
            cur = cur.and_then(Path::parent);
        }
        cur.map(Path::to_path_buf)
    } else {
        bundle
            .primary_image
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
    }
}

fn regenerate_location_catalog(db: &ManifestDb, operating_root: &Path) -> Result<Option<PathBuf>> {
    if !operating_root.exists() {
        return Ok(None);
    }
    let trip_name = operating_root.file_name().and_then(|n| n.to_str());
    let path =
        crate::organizer::regenerate_catalog_from_manifest(db, operating_root, trip_name, None)
            .with_context(|| {
                format!(
                    "Failed to regenerate catalog for '{}'",
                    operating_root.display()
                )
            })?;
    Ok(Some(path))
}

fn write_catalog_for_bundle(db: &ManifestDb, bundle: &AssetBundle) -> Result<Option<PathBuf>> {
    let Some(root) = infer_bundle_project_root(bundle) else {
        return Ok(None);
    };
    if !root.exists() {
        return Ok(None);
    }
    let mut legacy = crate::organizer::project_legacy_catalog(db, &root, None, None)?;
    // A bundle whose relative path omits its trip folder does not resolve against the directory
    // location table, so stamp the resolved override onto its catalog row explicitly.
    for item in &mut legacy.items {
        if item.bundle_id == bundle.bundle_id {
            item.location_name = Some(bundle.resolved_location_name.clone().unwrap_or_default());
        }
    }
    let catalog_path = root.join(crate::catalog::DEFAULT_CATALOG_FILENAME);
    crate::catalog::generate_html_catalog_with_policy(
        &legacy.trip_name,
        &legacy.items,
        legacy.mode,
        &catalog_path,
        crate::catalog::ThumbnailEmbeddingPolicy::Auto,
    )?;
    Ok(Some(catalog_path))
}

fn apply_bundle_location_ext(
    db: &ManifestDb,
    parent_manifest_path: Option<&Path>,
    parent_operating_root: Option<&Path>,
    target: &str,
    resolved: &ResolvedLocation,
    opts: EditOptions,
) -> Result<LocationOutcome> {
    let matches = db.find_candidate_bundle_entries_by_query(target)?;
    if matches.is_empty() {
        return Err(anyhow!("Photo bundle '{target}' not found in database"));
    }
    let (_, mut bundle) = select_target_bundle_with_prompt(target, matches, !opts.no_prompt)?;
    let mut dirty_catalog_roots = Vec::new();
    let mut catalog_path = None;

    let location_undo = if let Some(child_sync) = db.find_owning_child_for_bundle(&bundle)? {
        let child_path = resolve_child_manifest_path(parent_manifest_path, &child_sync);
        let child_db = open_verified_child_db(
            &child_path,
            parent_manifest_path,
            &child_sync.child_rel_path,
        )?;
        if child_db.get_bundle_by_id(&bundle.bundle_id)?.is_none() {
            let parent_desc = parent_manifest_path.map_or_else(
                || "<unknown parent manifest>".to_string(),
                |p| p.display().to_string(),
            );
            return Err(anyhow!(
                "Bundle '{}' is missing from owning child manifest '{}' (parent '{}'); aborting without mutating parent.",
                bundle.bundle_id,
                child_path.display(),
                parent_desc
            ));
        }

        let prev_child_loc = child_db.get_bundle_location(&bundle.bundle_id)?;
        let prev_parent_loc = db.get_bundle_location(&bundle.bundle_id)?;

        // Write child first, then mirror into parent.
        child_db.set_bundle_location(&bundle.bundle_id, resolved)?;
        if let Err(parent_err) = db.set_bundle_location(&bundle.bundle_id, resolved) {
            let rb = restore_bundle_location(&child_db, &bundle.bundle_id, prev_child_loc.as_ref());
            let parent_desc = parent_manifest_path.map_or_else(
                || "<unknown parent manifest>".to_string(),
                |p| p.display().to_string(),
            );
            return Err(match rb {
                Ok(()) => anyhow!(
                    "Failed to mirror bundle location into parent manifest '{parent_desc}' (rolled back child '{}'): {parent_err}",
                    child_path.display()
                ),
                Err(rb_err) => anyhow!(
                    "CRITICAL: Failed to mirror bundle location into parent manifest '{parent_desc}' ({parent_err}) AND failed to roll back child '{}' ({rb_err})",
                    child_path.display()
                ),
            });
        }

        let child_root = resolve_operating_root(&child_path);
        push_unique_root(&mut dirty_catalog_roots, child_root.clone());
        if let Some(parent_root) = parent_operating_root {
            push_unique_root(&mut dirty_catalog_roots, parent_root.to_path_buf());
        }

        if opts.refresh_catalog {
            // Bundle refresh remains best-effort after both manifests have committed.
            if child_root.exists() {
                let trip_name = child_root.file_name().and_then(|n| n.to_str());
                let _ = crate::organizer::regenerate_catalog_from_manifest(
                    &child_db,
                    &child_root,
                    trip_name,
                    None,
                );
            }
            if let Some(parent_root) = parent_operating_root {
                if parent_root.exists() {
                    let trip_name = parent_root.file_name().and_then(|n| n.to_str());
                    if let Ok(path) = crate::organizer::regenerate_catalog_from_manifest(
                        db,
                        parent_root,
                        trip_name,
                        None,
                    ) {
                        catalog_path = Some(path);
                    }
                }
            }
        }

        Some(LocationUndoEntry {
            directory_key: None,
            bundle_id: Some(bundle.bundle_id.clone()),
            previous_location: prev_child_loc,
            parent_previous_location: prev_parent_loc,
            child_manifest_path: Some(child_path),
            child_directory_key: None,
            parent_manifest_path: parent_manifest_path.map(Path::to_path_buf),
        })
    } else {
        let prev_parent_loc = db.get_bundle_location(&bundle.bundle_id)?;
        db.set_bundle_location(&bundle.bundle_id, resolved)?;
        crate::location::resolver::apply_location_precedence_cached(
            &mut bundle,
            &db.get_all_bundle_locations()?,
            &db.get_all_directory_locations()?,
        );
        if let Some(bundle_root) = infer_bundle_project_root(&bundle) {
            push_unique_root(&mut dirty_catalog_roots, bundle_root);
        }
        if let Some(parent_root) = parent_operating_root {
            push_unique_root(&mut dirty_catalog_roots, parent_root.to_path_buf());
        }
        if opts.refresh_catalog {
            catalog_path = write_catalog_for_bundle(db, &bundle)?;
        }
        Some(LocationUndoEntry {
            directory_key: None,
            bundle_id: Some(bundle.bundle_id.clone()),
            previous_location: prev_parent_loc.clone(),
            parent_previous_location: prev_parent_loc,
            child_manifest_path: None,
            child_directory_key: None,
            parent_manifest_path: parent_manifest_path.map(Path::to_path_buf),
        })
    };

    let summary = format!(
        "✓ Set photo '{}' ({}) location to '{}' (region: '{}')",
        bundle.original_stem, bundle.bundle_id, resolved.name, resolved.region_code
    );
    Ok(LocationOutcome {
        summary,
        catalog_path,
        dirty_catalog_roots,
        location_undo,
    })
}

/// Applies a resolved location override to a directory key or single photo bundle with
/// child-first parent-rollup write-through, deferred HTML control, and undo snapshots.
///
/// # Errors
/// Returns an error if the target bundle is missing/ambiguous, an owning child manifest is
/// missing or unreadable, DB writes fail, or catalog refresh fails.
pub fn apply_location_ext(
    db: &ManifestDb,
    db_path: &Path,
    directory_key: &str,
    file_target: Option<&str>,
    resolved: &ResolvedLocation,
    opts: EditOptions,
) -> Result<LocationOutcome> {
    let explicit_db = if db_path.as_os_str().is_empty() {
        None
    } else {
        Some(db_path)
    };
    let parent_manifest_path = resolve_parent_manifest_path(db, explicit_db);
    let parent_operating_root = parent_manifest_path.as_deref().map(resolve_operating_root);

    if let Some(target) = file_target {
        return apply_bundle_location_ext(
            db,
            parent_manifest_path.as_deref(),
            parent_operating_root.as_deref(),
            target,
            resolved,
            opts,
        );
    }

    let mut dirty_catalog_roots = Vec::new();
    let mut catalog_path = None;
    let location_undo = if let Some((child_sync, child_key)) =
        find_owning_child_for_dir_key(db, directory_key)?
    {
        let child_path = resolve_child_manifest_path(parent_manifest_path.as_deref(), &child_sync);
        let child_db = open_verified_child_db(
            &child_path,
            parent_manifest_path.as_deref(),
            &child_sync.child_rel_path,
        )?;
        let prev_child_loc = child_db.get_directory_location(&child_key)?;
        let prev_parent_loc = db.get_directory_location(directory_key)?;

        // Write child first, then mirror into parent.
        child_db.set_directory_location(&child_key, resolved)?;
        if let Err(parent_err) = db.set_directory_location(directory_key, resolved) {
            let rb = restore_directory_location(&child_db, &child_key, prev_child_loc.as_ref());
            let parent_desc = parent_manifest_path.as_deref().map_or_else(
                || "<unknown parent manifest>".to_string(),
                |p| p.display().to_string(),
            );
            return Err(match rb {
                Ok(()) => anyhow!(
                    "Failed to mirror directory location into parent manifest '{parent_desc}' (rolled back child '{}'): {parent_err}",
                    child_path.display()
                ),
                Err(rb_err) => anyhow!(
                    "CRITICAL: Failed to mirror directory location into parent manifest '{parent_desc}' ({parent_err}) AND failed to roll back child '{}' ({rb_err})",
                    child_path.display()
                ),
            });
        }

        let child_root = resolve_operating_root(&child_path);
        push_unique_root(&mut dirty_catalog_roots, child_root.clone());
        if let Some(parent_root) = &parent_operating_root {
            push_unique_root(&mut dirty_catalog_roots, parent_root.clone());
        }
        if opts.refresh_catalog {
            let _child_catalog =
                regenerate_location_catalog(&child_db, &child_root).with_context(|| {
                    format!(
                        "Failed to regenerate child catalog for '{}'",
                        child_root.display()
                    )
                })?;
            if let Some(parent_root) = &parent_operating_root {
                catalog_path = regenerate_location_catalog(db, parent_root).with_context(|| {
                    format!(
                        "Failed to regenerate parent catalog for '{}'",
                        parent_root.display()
                    )
                })?;
            }
        }

        Some(LocationUndoEntry {
            directory_key: Some(directory_key.to_string()),
            bundle_id: None,
            previous_location: prev_child_loc,
            parent_previous_location: prev_parent_loc,
            child_manifest_path: Some(child_path),
            child_directory_key: Some(child_key),
            parent_manifest_path,
        })
    } else {
        let prev_parent_loc = db.get_directory_location(directory_key)?;
        db.set_directory_location(directory_key, resolved)?;
        if let Some(parent_root) = &parent_operating_root {
            push_unique_root(&mut dirty_catalog_roots, parent_root.clone());
        }
        if opts.refresh_catalog {
            match parent_operating_root.as_deref() {
                Some(parent_root) => {
                    catalog_path =
                        regenerate_location_catalog(db, parent_root).with_context(|| {
                            format!(
                                "Failed to regenerate standalone catalog for '{}'",
                                parent_root.display()
                            )
                        })?;
                }
                None => {
                    return Err(anyhow!(
                        "Failed to regenerate standalone catalog for directory '{directory_key}': manifest path is unavailable"
                    ));
                }
            }
        }
        Some(LocationUndoEntry {
            directory_key: Some(directory_key.to_string()),
            bundle_id: None,
            previous_location: prev_parent_loc.clone(),
            parent_previous_location: prev_parent_loc,
            child_manifest_path: None,
            child_directory_key: None,
            parent_manifest_path,
        })
    };

    Ok(LocationOutcome {
        summary: format!(
            "✓ Set directory '{directory_key}' location to '{}' (region: '{}')",
            resolved.name, resolved.region_code
        ),
        catalog_path,
        dirty_catalog_roots,
        location_undo,
    })
}

fn verify_and_prepare_move(current: &Path, expected_inode: u64, restore_to: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(current).with_context(|| {
        format!(
            "Cannot revert '{}' to '{}': current file is missing",
            current.display(),
            restore_to.display()
        )
    })?;
    if expected_inode != 0 && meta.ino() != expected_inode {
        return Err(anyhow!(
            "Refusing to clobber '{}': inode mismatch (expected {}, found {}); file appears externally replaced",
            current.display(),
            expected_inode,
            meta.ino()
        ));
    }
    if restore_to != current && fs::symlink_metadata(restore_to).is_ok() {
        let dst_meta = fs::symlink_metadata(restore_to)?;
        if expected_inode == 0 || dst_meta.ino() != expected_inode {
            return Err(anyhow!(
                "Refusing to overwrite unrelated file at '{}' (inode {}) while reverting '{}'",
                restore_to.display(),
                dst_meta.ino(),
                current.display()
            ));
        }
    }
    Ok(())
}

fn mark_dirty_root(dirty_roots: &mut Vec<PathBuf>, root: Option<&Path>) {
    if let Some(root) = root {
        push_unique_root(dirty_roots, root.to_path_buf());
    }
}

fn revert_inplace_rename_entry(
    db: &ManifestDb,
    entry: &BundleUndoEntry,
    dirty_roots: &mut Vec<PathBuf>,
    dirty_root: Option<&Path>,
) -> Result<()> {
    if entry.new_primary_path == entry.previous_primary_path {
        return Ok(());
    }
    verify_and_prepare_move(
        &entry.new_primary_path,
        entry.new_primary_inode,
        &entry.previous_primary_path,
    )?;

    // Gather matching companion/sidecar rename ops from the latest rename batch if any.
    let ops = db.get_bundle_operations(&entry.bundle_id)?;
    let mut batch_ops: Vec<(i64, PathBuf, PathBuf, u64)> = Vec::new();
    let new_dir = entry.new_primary_path.parent();
    for op in ops.iter().rev() {
        if op.operation_type != "in_place_rename" || op.status != "renamed" {
            continue;
        }
        if op.dest_path == entry.new_primary_path {
            if let Some(op_id) = op.op_id {
                batch_ops.push((
                    op_id,
                    op.dest_path.clone(),
                    op.source_path.clone(),
                    entry.new_primary_inode,
                ));
            }
            break;
        }
        if new_dir.is_some() && op.dest_path.parent() == new_dir {
            if let Some(op_id) = op.op_id {
                batch_ops.push((
                    op_id,
                    op.dest_path.clone(),
                    op.source_path.clone(),
                    op.source_inode,
                ));
            }
        }
    }

    // Pre-verify every file in the batch before mutating disk.
    for (_, cur, restore, ino) in &batch_ops {
        if cur != restore && cur != &entry.new_primary_path {
            verify_and_prepare_move(cur, *ino, restore)?;
        }
    }

    if let Some(parent) = entry.previous_primary_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(&entry.new_primary_path, &entry.previous_primary_path).with_context(|| {
        format!(
            "Failed to revert rename '{}' -> '{}'",
            entry.new_primary_path.display(),
            entry.previous_primary_path.display()
        )
    })?;
    mark_dirty_root(dirty_roots, dirty_root);

    for (op_id, cur, restore, _) in batch_ops {
        if cur != entry.new_primary_path && cur != restore && fs::symlink_metadata(&cur).is_ok() {
            if let Some(parent) = restore.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(&cur, &restore).with_context(|| {
                format!(
                    "Failed to revert companion/sidecar rename '{}' -> '{}'",
                    cur.display(),
                    restore.display()
                )
            })?;
            mark_dirty_root(dirty_roots, dirty_root);
        }
        db.update_operation_status(op_id, "reverted")?;
    }

    Ok(())
}

fn revert_hierarchy_entry(
    db: &ManifestDb,
    entry: &BundleUndoEntry,
    operating_root: &Path,
    dirty_roots: &mut Vec<PathBuf>,
    dirty_root: Option<&Path>,
) -> Result<()> {
    if entry.new_primary_path == entry.previous_primary_path {
        return Ok(());
    }
    verify_and_prepare_move(
        &entry.new_primary_path,
        entry.new_primary_inode,
        &entry.previous_primary_path,
    )?;

    let new_dir = entry.new_primary_path.parent().map(Path::to_path_buf);
    let prev_dir = entry.previous_primary_path.parent().map(Path::to_path_buf);
    let ops = db.get_bundle_operations(&entry.bundle_id)?;
    let mut to_move: Vec<(i64, PathBuf, PathBuf, u64)> = Vec::new();
    for op in ops {
        if op.operation_type != "hardlink" || op.status != "linked" {
            continue;
        }
        if let Some(op_id) = op.op_id {
            if op.dest_path == entry.new_primary_path {
                to_move.push((
                    op_id,
                    op.dest_path,
                    entry.previous_primary_path.clone(),
                    entry.new_primary_inode,
                ));
            } else if new_dir.is_some()
                && op.dest_path.parent() == new_dir.as_deref()
                && prev_dir.is_some()
            {
                if let (Some(fname), Some(pd)) = (op.dest_path.file_name(), &prev_dir) {
                    to_move.push((op_id, op.dest_path.clone(), pd.join(fname), op.source_inode));
                }
            }
        }
    }

    for (_, cur, restore, ino) in &to_move {
        if cur != restore && cur != &entry.new_primary_path {
            verify_and_prepare_move(cur, *ino, restore)?;
        }
    }

    if let Some(pd) = &prev_dir {
        fs::create_dir_all(pd)?;
    }
    fs::rename(&entry.new_primary_path, &entry.previous_primary_path).with_context(|| {
        format!(
            "Failed to revert hardlink move '{}' -> '{}'",
            entry.new_primary_path.display(),
            entry.previous_primary_path.display()
        )
    })?;
    mark_dirty_root(dirty_roots, dirty_root);

    for (op_id, cur, restore, _) in to_move {
        if cur != entry.new_primary_path && cur != restore && fs::symlink_metadata(&cur).is_ok() {
            fs::rename(&cur, &restore).with_context(|| {
                format!(
                    "Failed to revert hardlink '{}' -> '{}'",
                    cur.display(),
                    restore.display()
                )
            })?;
            mark_dirty_root(dirty_roots, dirty_root);
        }
        db.update_operation_dest(op_id, &restore)?;
    }

    if let Some(nd) = new_dir {
        let mut prune = HashSet::new();
        prune.insert(nd);
        prune_empty_hierarchy_dirs(operating_root, prune);
    }

    Ok(())
}

fn revert_parent_mirrored_hardlinks(
    parent_db: &ManifestDb,
    parent_root: &Path,
    entry: &BundleUndoEntry,
    dirty_roots: &mut Vec<PathBuf>,
    dirty_root: Option<&Path>,
) -> Result<()> {
    let can_root = fs::canonicalize(parent_root).ok();
    let eff_root = can_root.as_deref().unwrap_or(parent_root);
    let (parent_decision, parent_category, parent_species_slug) = entry.parent_restore_state();
    let prev_dir = entry
        .previous_parent_hardlink_dir
        .clone()
        .unwrap_or_else(|| {
            build_output_destination_path(
                eff_root,
                parent_category,
                parent_species_slug,
                parent_decision.routing_tier,
            )
        });
    let ops = parent_db.get_bundle_operations(&entry.bundle_id)?;
    let mut moves = Vec::new();
    for op in ops {
        if op.operation_type != "hardlink" || op.status != "linked" {
            continue;
        }
        if !is_path_under_root(&op.dest_path, parent_root, can_root.as_deref())
            || op.dest_path == entry.new_primary_path
        {
            continue;
        }
        if let (Some(op_id), Some(fname)) = (op.op_id, op.dest_path.file_name()) {
            let restore = prev_dir.join(fname);
            if op.dest_path != restore {
                verify_and_prepare_move(&op.dest_path, op.source_inode, &restore)?;
                moves.push((op_id, op.dest_path, restore));
            }
        }
    }
    if moves.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(&prev_dir)?;
    let mut prune = HashSet::new();
    for (op_id, cur, restore) in moves {
        if let Some(p) = cur.parent() {
            prune.insert(p.to_path_buf());
        }
        fs::rename(&cur, &restore)?;
        mark_dirty_root(dirty_roots, dirty_root);
        parent_db.update_operation_dest(op_id, &restore)?;
    }
    prune_empty_hierarchy_dirs(parent_root, prune);
    Ok(())
}

/// Reverts previously captured [`BundleUndoEntry`] snapshots in reverse order, verifying
/// expected paths and inodes before touching files on disk so unrelated external replacements
/// are never clobbered.
///
/// # Returns
/// Deduplicated list of catalog roots affected by the rollback.
///
/// # Errors
/// Returns an error if a manifest cannot be opened/updated, a target file is missing, or an
/// inode mismatch indicates external modification.
fn revert_single_edit_undo_entry(
    entry: &BundleUndoEntry,
    dirty_roots: &mut Vec<PathBuf>,
) -> Result<()> {
    if let Some(child_path) = &entry.child_manifest_path {
        let child_db = ManifestDb::open(child_path).with_context(|| {
            format!(
                "Failed to open child manifest '{}' for undo",
                child_path.display()
            )
        })?;
        let child_mode = entry.child_mode.unwrap_or(OrganizationMode::InPlace);
        let child_root = entry
            .child_operating_root
            .clone()
            .unwrap_or_else(|| resolve_operating_root(child_path));

        match child_mode {
            OrganizationMode::InPlaceRename => revert_inplace_rename_entry(
                &child_db,
                entry,
                dirty_roots,
                Some(child_root.as_path()),
            )?,
            OrganizationMode::HierarchicalHardlinkHierarchy => revert_hierarchy_entry(
                &child_db,
                entry,
                &child_root,
                dirty_roots,
                Some(child_root.as_path()),
            )?,
            OrganizationMode::InPlace => {}
        }

        child_db.restore_bundle_decision_state(
            &entry.bundle_id,
            &entry.previous_category,
            &entry.previous_species_slug,
            &entry.previous_decision,
        )?;
        push_unique_root(dirty_roots, child_root.clone());
        if let Some(prev_child_bundle) = &entry.previous_child_bundle {
            child_db.update_bundle_json(&entry.bundle_id, prev_child_bundle)?;
        }
    }

    if let Some(parent_path) = &entry.parent_manifest_path {
        let parent_db = ManifestDb::open(parent_path).with_context(|| {
            format!(
                "Failed to open parent manifest '{}' for undo",
                parent_path.display()
            )
        })?;
        let parent_mode = entry.parent_mode.unwrap_or(OrganizationMode::InPlace);
        let parent_root = entry
            .parent_operating_root
            .clone()
            .unwrap_or_else(|| resolve_operating_root(parent_path));

        if entry.child_manifest_path.is_none() {
            match parent_mode {
                OrganizationMode::InPlaceRename => revert_inplace_rename_entry(
                    &parent_db,
                    entry,
                    dirty_roots,
                    Some(parent_root.as_path()),
                )?,
                OrganizationMode::HierarchicalHardlinkHierarchy => revert_hierarchy_entry(
                    &parent_db,
                    entry,
                    &parent_root,
                    dirty_roots,
                    Some(parent_root.as_path()),
                )?,
                OrganizationMode::InPlace => {}
            }
        } else if parent_mode == OrganizationMode::HierarchicalHardlinkHierarchy {
            revert_parent_mirrored_hardlinks(
                &parent_db,
                &parent_root,
                entry,
                dirty_roots,
                Some(parent_root.as_path()),
            )?;
        }

        let (parent_decision, parent_category, parent_species_slug) = entry.parent_restore_state();
        parent_db.restore_bundle_decision_state(
            &entry.bundle_id,
            parent_category,
            parent_species_slug,
            parent_decision,
        )?;
        push_unique_root(dirty_roots, parent_root.clone());
        if let Some(prev_parent_bundle) = &entry.previous_parent_bundle {
            parent_db.update_bundle_json(&entry.bundle_id, prev_parent_bundle)?;
        }
    } else if entry.child_manifest_path.is_none() {
        let mode = entry.parent_mode.unwrap_or(OrganizationMode::InPlace);
        if mode == OrganizationMode::InPlaceRename
            && entry.new_primary_path != entry.previous_primary_path
        {
            verify_and_prepare_move(
                &entry.new_primary_path,
                entry.new_primary_inode,
                &entry.previous_primary_path,
            )?;
            fs::rename(&entry.new_primary_path, &entry.previous_primary_path)?;
        }
    }
    Ok(())
}

/// Reverts previously captured [`BundleUndoEntry`] snapshots in reverse order, verifying
/// expected paths and inodes before touching files on disk so unrelated external replacements
/// are never clobbered.
///
/// # Returns
/// Deduplicated list of catalog roots affected by the rollback.
///
/// # Errors
/// Returns an error if any manifest cannot be opened/updated, a target file is missing, or an
/// inode mismatch indicates external modification. All entries are attempted even if an earlier
/// entry fails, and every failure is reported.
pub fn revert_edit_undo_entries(entries: &[BundleUndoEntry]) -> Result<Vec<PathBuf>> {
    let report = revert_edit_undo_entries_report(entries);
    if report.is_success() {
        Ok(report.dirty_roots)
    } else {
        Err(anyhow!(report.error_message()))
    }
}

/// Reverts previously captured [`BundleUndoEntry`] snapshots in reverse order and returns
/// structured partial-failure details.
///
/// Failed entries are reported in [`UndoRevertReport::failures`] with their input indices; dirty
/// roots recorded for successful (or partially applied) entries are always returned so callers
/// can refresh catalogs for state that actually changed.
#[must_use]
pub fn revert_edit_undo_entries_report(entries: &[BundleUndoEntry]) -> UndoRevertReport {
    let mut report = UndoRevertReport::default();
    for (index, entry) in entries.iter().enumerate().rev() {
        match revert_single_edit_undo_entry(entry, &mut report.dirty_roots) {
            Ok(()) => report.reverted_indices.push(index),
            Err(err) => report.failures.push(UndoRevertFailure {
                entry_index: index,
                message: format!("bundle '{}': {err:#}", entry.bundle_id),
            }),
        }
    }
    report.reverted_indices.sort_unstable();
    report
}
