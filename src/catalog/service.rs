//! Shared catalog read-model snapshot, filtering/sorting, and debounced HTML sync services.
//!
//! Provides a lightweight, embedding-free view of an archive's `manifest.sqlite` suitable for
//! desktop UI shells and shared core workflows without parsing HTML or loading base64 thumbnails.

use crate::catalog::model::CatalogItem;
use crate::catalog::resolve_manifest_db_path;
use crate::db::{ChildSyncRecord, ManifestDb, RunSummary};
use crate::location::resolver::{apply_location_precedence_cached, ResolvedLocation};
use crate::types::{
    is_dataless_file, AssetBundle, AssetCategory, OrganizationMode, RenderCatalogConfig,
    ReviewState, RoutingTier, SpeciesPrediction,
};
use anyhow::{bail, Result};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Computes `(is_local, is_evicted)` for an active primary path without opening file contents.
///
/// Dataless inspection follows symlink targets through `is_dataless_file`; existing local files
/// must resolve (via non-opening metadata) to a regular file rather than a directory or special
/// entry. Evicted paths short-circuit locality so no further metadata traversal is attempted.
pub fn active_primary_locality(active_path: &Path) -> (bool, bool) {
    let is_evicted = is_dataless_file(active_path);
    let is_local = !is_evicted && fs::metadata(active_path).is_ok_and(|meta| meta.is_file());
    (is_local, is_evicted)
}

/// Lightweight, embedding-free projection of a single catalog bundle for UI and query consumers.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogRow {
    /// Unique bundle identifier (BLAKE3 hash of canonical primary image path).
    pub bundle_id: String,
    /// Original file stem without extension.
    pub original_stem: String,
    /// Primary asset path as stored in the manifest.
    pub primary_image: PathBuf,
    /// Active path for the primary asset (matches `primary_image` in-place).
    pub current_path: PathBuf,
    /// Companion image files (e.g. paired JPEG alongside RAW).
    pub companion_images: Vec<PathBuf>,
    /// Metadata sidecar files (e.g. `.xmp`).
    pub sidecar_files: Vec<PathBuf>,
    /// Archive-relative path if recorded.
    pub relative_path: Option<PathBuf>,
    /// Immediate trip folder name.
    pub trip_folder_name: String,
    /// Relative subdirectory inside the archive root, if nested.
    pub subdirectory: Option<String>,
    /// Capture timestamp in UTC epoch milliseconds, if known.
    pub capture_timestamp_ms: Option<i64>,
    /// Formatted capture date (`YYYY-MM-DD`), if known.
    pub capture_date: Option<String>,
    /// Resolved human-readable location name after precedence rules.
    pub location_name: Option<String>,
    /// Source of the resolved location (e.g. `ExifGps`, `directory`).
    pub location_source: Option<String>,
    /// Temporal burst cluster identifier, if grouped.
    pub burst_id: Option<String>,
    /// Display species or sentinel name.
    pub assigned_species: String,
    /// Directory/canonical species slug.
    pub assigned_species_slug: String,
    /// Scientific binomial name, if known.
    pub scientific_name: Option<String>,
    /// Effective taxonomic or genre category (tier-authoritative).
    pub category: AssetCategory,
    /// Authoritative routing tier.
    pub routing_tier: RoutingTier,
    /// Pre-burst single-frame confidence score.
    pub frame_confidence: f32,
    /// Final confidence score (after burst consensus smoothing).
    pub confidence: f32,
    /// Subject detector confidence score.
    pub detection_confidence: f32,
    /// Raw stored `is_user_override` column.
    pub is_user_override: bool,
    /// Human review state for this decision.
    pub review_state: ReviewState,
    /// Top model predictions for candidate display.
    pub top_predictions: Vec<SpeciesPrediction>,
    /// Whether the active primary file currently exists locally and is not `SF_DATALESS`.
    pub is_local: bool,
    /// Whether the active primary file is flagged macOS FileProvider `SF_DATALESS`.
    pub is_evicted: bool,
}

impl CatalogRow {
    /// Returns the active primary path (`current_path` when set, else `primary_image`).
    ///
    /// This is a pure path accessor and never performs filesystem metadata checks.
    #[must_use]
    pub fn active_primary_path(&self) -> &Path {
        if self.current_path.as_os_str().is_empty() {
            &self.primary_image
        } else {
            &self.current_path
        }
    }

    /// Returns `true` if this row has been reviewed (validated or corrected) by a human.
    #[must_use]
    pub fn is_human_reviewed(&self) -> bool {
        self.is_user_override || self.review_state != ReviewState::None
    }
}

/// Filter criteria for [`CatalogSnapshot::filter_and_sort`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogFilter {
    /// Match only rows with this routing tier.
    pub routing_tier: Option<RoutingTier>,
    /// Match only rows with this human review state.
    pub review_state: Option<ReviewState>,
    /// Match only human-reviewed (`Some(true)`) or unreviewed (`Some(false)`) rows.
    pub human_reviewed: Option<bool>,
    /// Match only rows belonging to this asset category.
    pub category: Option<AssetCategory>,
    /// Case-insensitive exact match on species display name or slug.
    pub species: Option<String>,
    /// Match rows inside this archive subdirectory (exact or child prefix).
    pub subdirectory: Option<String>,
    /// Case-insensitive substring query across species, scientific name, stem, filename, location, and subdirectory.
    pub search_query: Option<String>,
    /// Match only cloud-evicted (`Some(true)`) or non-evicted (`Some(false)`) rows.
    pub evicted_only: Option<bool>,
}

/// Sort order for [`CatalogSnapshot::filter_and_sort`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CatalogSort {
    /// Most recent captures first; missing timestamps last.
    #[default]
    CaptureDateDesc,
    /// Oldest captures first; missing timestamps last.
    CaptureDateAsc,
    /// Highest final confidence first.
    ConfidenceDesc,
    /// Lowest final confidence first.
    ConfidenceAsc,
    /// Alphabetical by species display name, then filename.
    SpeciesAsc,
    /// Alphabetical by primary filename.
    FilenameAsc,
}

/// Per-species count breakdown returned by [`CatalogSnapshot::species_tally`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeciesTallyEntry {
    /// Display species name.
    pub species: String,
    /// Canonical species slug.
    pub slug: String,
    /// Taxonomic or genre category.
    pub category: AssetCategory,
    /// Total rows assigned to this species.
    pub count: usize,
    /// Rows routed as [`RoutingTier::ConfirmedSpecies`].
    pub confirmed_count: usize,
    /// Rows routed as [`RoutingTier::NeedsReview`].
    pub needs_review_count: usize,
}

/// In-memory snapshot of an archive's manifest loaded without 512-d embeddings or HTML parsing.
#[derive(Debug, Clone)]
pub struct CatalogSnapshot {
    /// Archive root directory passed to [`CatalogSnapshot::load`].
    pub archive_root: PathBuf,
    /// Resolved path to `manifest.sqlite`.
    pub manifest_path: PathBuf,
    /// Effective organization mode for this snapshot.
    pub mode: OrganizationMode,
    /// Projected catalog rows.
    pub rows: Vec<CatalogRow>,
    /// Child sync records loaded from `parent_child_sync`.
    pub child_sync_records: Vec<ChildSyncRecord>,
    /// Directory location overrides keyed by path key.
    pub directory_locations: HashMap<String, ResolvedLocation>,
    /// Bundle-level location overrides keyed by `bundle_id`.
    pub bundle_locations: HashMap<String, ResolvedLocation>,
    /// Recorded pipeline runs in the manifest.
    pub runs: Vec<RunSummary>,
    /// Sorted unique subdirectories (including ancestors) present in `rows`.
    pub directories: Vec<String>,
    owning_child_by_bundle: HashMap<String, usize>,
    burst_index: HashMap<String, Vec<usize>>,
}

impl CatalogSnapshot {
    /// Loads a lightweight snapshot directly from the archive's SQLite manifest.
    ///
    /// Never parses HTML, never loads base64 thumbnails, never reads 512-d visual embeddings,
    /// and never creates a missing manifest directory or database file.
    ///
    /// # Arguments
    /// * `archive_root` - Archive directory (or explicit manifest file path).
    /// * `mode_hint` - Optional organization mode used for manifest path resolution.
    ///
    /// # Errors
    /// Returns an error if no manifest exists at the resolved location or if SQLite queries fail.
    pub fn load(archive_root: &Path, mode_hint: Option<OrganizationMode>) -> Result<Self> {
        let manifest_path = if archive_root.is_file() {
            archive_root.to_path_buf()
        } else {
            resolve_manifest_db_path(None, None, Some(archive_root), mode_hint)
        };

        if !manifest_path.exists() {
            bail!(
                "Manifest database not found at '{}'.",
                manifest_path.display()
            );
        }

        let db = match ManifestDb::open(&manifest_path) {
            Ok(db) => db,
            Err(err) => {
                let lower = err.to_string().to_lowercase();
                if lower.contains("readonly")
                    || lower.contains("read-only")
                    || lower.contains("permission denied")
                    || lower.contains("locked")
                    || lower.contains("busy")
                {
                    ManifestDb::open_read_only(&manifest_path)?
                } else {
                    return Err(err);
                }
            }
        };
        let mode = match mode_hint {
            Some(m) => m,
            None => db
                .get_latest_run_mode()?
                .unwrap_or(OrganizationMode::InPlace),
        };

        let raw_bundles = db.get_all_bundles_lightweight(None)?;
        let active_ops = if mode == OrganizationMode::InPlace {
            HashMap::new()
        } else {
            db.get_all_active_operations_by_bundle()?
        };
        let child_sync_records = db.get_child_sync_records()?;
        let directory_locations = db.get_all_directory_locations()?;
        let bundle_locations = db.get_all_bundle_locations()?;
        let runs = db.list_runs()?;

        let mut rows = Vec::with_capacity(raw_bundles.len());
        let mut dir_set = HashSet::new();
        let mut owning_child_by_bundle = HashMap::new();
        let mut burst_index: HashMap<String, Vec<usize>> = HashMap::new();

        for (decision, mut bundle) in raw_bundles {
            apply_location_precedence_cached(&mut bundle, &bundle_locations, &directory_locations);

            if let Some(child_idx) = match_owning_child_index(&bundle, &child_sync_records) {
                owning_child_by_bundle.insert(bundle.bundle_id.clone(), child_idx);
            }

            let resolved_current_path = active_ops.get(&bundle.bundle_id).and_then(|ops| {
                let target_type = match mode {
                    OrganizationMode::InPlaceRename => "in_place_rename",
                    OrganizationMode::HierarchicalHardlinkHierarchy => "hardlink",
                    OrganizationMode::InPlace => return None,
                };
                ops.iter()
                    .rev()
                    .find(|op| {
                        op.operation_type == target_type
                            && (op.source_path == bundle.primary_image
                                || bundle
                                    .primary_image
                                    .file_name()
                                    .is_some_and(|f| op.source_path.file_name() == Some(f)))
                    })
                    .map(|op| op.dest_path.clone())
            });

            let item = CatalogItem::from_bundle_and_decision(
                &bundle,
                &decision,
                resolved_current_path,
                None,
                None,
            );
            if let Some(ref subdir) = item.subdirectory {
                insert_ancestor_dirs(&mut dir_set, subdir);
            }

            let active_path = item.active_primary_path();
            let (is_local, is_evicted) = active_primary_locality(active_path);

            let row_idx = rows.len();
            if let Some(ref bid) = decision.burst_id {
                burst_index.entry(bid.clone()).or_default().push(row_idx);
            }

            let assigned_species_slug = decision.assigned_species_slug().to_string();
            let is_user_override = decision.has_user_override();

            rows.push(CatalogRow {
                bundle_id: bundle.bundle_id,
                original_stem: bundle.original_stem,
                primary_image: bundle.primary_image,
                current_path: item.current_path,
                companion_images: bundle.companion_images,
                sidecar_files: bundle.sidecar_files,
                relative_path: bundle.relative_path,
                trip_folder_name: bundle.trip_folder_name,
                subdirectory: item.subdirectory,
                capture_timestamp_ms: bundle.capture_timestamp_ms,
                capture_date: item.capture_date,
                location_name: bundle.resolved_location_name,
                location_source: item.location_source,
                burst_id: decision.burst_id,
                assigned_species: item.assigned_species,
                assigned_species_slug,
                scientific_name: item.scientific_name,
                category: item.category,
                routing_tier: item.routing_tier,
                frame_confidence: decision.frame_confidence,
                confidence: decision.final_confidence,
                detection_confidence: decision.detection_confidence,
                is_user_override,
                review_state: decision.review_state,
                top_predictions: decision.top_predictions,
                is_local,
                is_evicted,
            });
        }

        for indices in burst_index.values_mut() {
            indices.sort_by(|&a, &b| compare_capture_asc(&rows[a], &rows[b]));
        }

        let mut directories: Vec<String> = dir_set.into_iter().collect();
        directories.sort();

        Ok(Self {
            archive_root: archive_root.to_path_buf(),
            manifest_path,
            mode,
            rows,
            child_sync_records,
            directory_locations,
            bundle_locations,
            runs,
            directories,
            owning_child_by_bundle,
            burst_index,
        })
    }

    /// Returns row indices matching `filter`, ordered according to `sort`.
    #[must_use]
    pub fn filter_and_sort(&self, filter: &CatalogFilter, sort: CatalogSort) -> Vec<usize> {
        let query_norm = filter
            .search_query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(str::to_lowercase);
        let species_norm = filter
            .species
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        let subdir_norm = filter
            .subdirectory
            .as_deref()
            .map(|s| s.trim_matches('/'))
            .filter(|s| !s.is_empty() && *s != ".");

        let mut indices: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row_matches_filter(
                    row,
                    filter,
                    query_norm.as_deref(),
                    species_norm.as_deref(),
                    subdir_norm,
                )
            })
            .map(|(idx, _)| idx)
            .collect();

        indices.sort_by(|&a, &b| compare_rows(&self.rows[a], &self.rows[b], sort));
        indices
    }

    /// Aggregates per-species counts across all non-`NoBirdDetected` rows,
    /// sorted descending by total count and then ascending by species name.
    #[must_use]
    pub fn species_tally(&self) -> Vec<SpeciesTallyEntry> {
        let mut by_key: HashMap<(String, String), SpeciesTallyEntry> = HashMap::new();

        for row in &self.rows {
            if row.routing_tier == RoutingTier::NoBirdDetected
                || row.assigned_species.is_empty()
                || row.assigned_species.starts_with('_')
            {
                continue;
            }
            let key = (
                row.category.as_str().to_string(),
                row.assigned_species.to_lowercase(),
            );
            let entry = by_key.entry(key).or_insert_with(|| SpeciesTallyEntry {
                species: row.assigned_species.clone(),
                slug: row.assigned_species_slug.clone(),
                category: row.category.clone(),
                count: 0,
                confirmed_count: 0,
                needs_review_count: 0,
            });
            entry.count += 1;
            match row.routing_tier {
                RoutingTier::ConfirmedSpecies => entry.confirmed_count += 1,
                RoutingTier::NeedsReview => entry.needs_review_count += 1,
                RoutingTier::NoBirdDetected => {}
            }
        }

        let mut entries: Vec<SpeciesTallyEntry> = by_key.into_values().collect();
        entries.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.species.cmp(&b.species))
        });
        entries
    }

    /// Returns row indices of assets flagged macOS FileProvider `SF_DATALESS`.
    #[must_use]
    pub fn evicted_indices(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.is_evicted)
            .map(|(idx, _)| idx)
            .collect()
    }

    /// Returns row indices belonging to `burst_id`, ordered chronologically.
    #[must_use]
    pub fn burst_group(&self, burst_id: &str) -> Vec<usize> {
        self.burst_index.get(burst_id).cloned().unwrap_or_default()
    }

    /// Returns the owning child trip sync record for `bundle_id` in a parent rollup, if any.
    #[must_use]
    pub fn owning_child_for(&self, bundle_id: &str) -> Option<&ChildSyncRecord> {
        self.owning_child_by_bundle
            .get(bundle_id)
            .and_then(|&idx| self.child_sync_records.get(idx))
    }
}

/// Tracks archive roots with pending manifest edits and coordinates debounced HTML regeneration.
#[derive(Debug, Default)]
pub struct HtmlSyncCoordinator {
    dirty: HashMap<PathBuf, Instant>,
}

impl HtmlSyncCoordinator {
    /// Creates an empty coordinator with no dirty archive roots.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks `root` as dirty and resets its debounce timer to now.
    pub fn mark_dirty(&mut self, root: PathBuf) {
        self.dirty.insert(root, Instant::now());
    }

    /// Returns `true` if `root` currently has an un-flushed HTML regeneration pending.
    #[must_use]
    pub fn is_dirty(&self, root: &Path) -> bool {
        self.dirty.contains_key(root)
    }

    /// Returns the number of dirty archive roots awaiting sync.
    #[must_use]
    pub fn dirty_count(&self) -> usize {
        self.dirty.len()
    }

    /// Removes and returns all archive roots that have remained idle for at least `debounce`.
    ///
    /// Never blocks or performs disk I/O.
    pub fn take_due(&mut self, debounce: Duration) -> Vec<PathBuf> {
        let now = Instant::now();
        let mut due = Vec::new();
        self.dirty.retain(|root, marked_at| {
            if now.saturating_duration_since(*marked_at) >= debounce {
                due.push(root.clone());
                false
            } else {
                true
            }
        });
        due.sort();
        due
    }

    /// Removes `root` from the dirty set without regenerating its catalog.
    pub fn clear_dirty(&mut self, root: &Path) {
        self.dirty.remove(root);
    }

    /// Synchronously regenerates the standalone HTML catalog for `root` if it is dirty.
    ///
    /// Leaves unrelated dirty roots untouched and clears `root` only on success.
    ///
    /// # Errors
    /// Returns an error if regenerating the catalog for `root` fails.
    pub fn flush_root(&mut self, root: &Path) -> Result<bool> {
        if !self.dirty.contains_key(root) {
            return Ok(false);
        }
        let cfg = RenderCatalogConfig {
            input: root.to_path_buf(),
            output_file: None,
            trip_name: None,
            mode: None,
            no_thumbnails: false,
        };
        crate::organizer::render_catalog_standalone(&cfg)?;
        self.dirty.remove(root);
        Ok(true)
    }

    /// Synchronously regenerates standalone HTML catalogs for all dirty archive roots.
    ///
    /// Already-rendered roots are cleared from the dirty set even if a later root fails,
    /// leaving un-rendered roots dirty for retry.
    ///
    /// # Errors
    /// Returns the first error encountered while regenerating any dirty archive root.
    pub fn flush_all(&mut self) -> Result<Vec<PathBuf>> {
        let mut roots: Vec<PathBuf> = self.dirty.keys().cloned().collect();
        roots.sort();
        let mut rendered = Vec::with_capacity(roots.len());
        for root in roots {
            let cfg = RenderCatalogConfig {
                input: root.clone(),
                output_file: None,
                trip_name: None,
                mode: None,
                no_thumbnails: false,
            };
            crate::organizer::render_catalog_standalone(&cfg)?;
            self.dirty.remove(&root);
            rendered.push(root);
        }
        Ok(rendered)
    }
}

fn insert_ancestor_dirs(dir_set: &mut HashSet<String>, subdir: &str) {
    let mut current = Some(Path::new(subdir));
    while let Some(path) = current {
        let s = path.to_string_lossy();
        if !s.is_empty() && s != "." {
            dir_set.insert(s.into_owned());
        }
        current = path.parent();
    }
}

fn match_owning_child_index(bundle: &AssetBundle, syncs: &[ChildSyncRecord]) -> Option<usize> {
    let has_rel_dir = bundle.relative_path.as_ref().is_some_and(|rel| {
        let rel_clean = rel.strip_prefix(".").unwrap_or(rel);
        rel_clean
            .parent()
            .is_some_and(|p| !p.as_os_str().is_empty())
    });

    if let Some(rel) = &bundle.relative_path {
        let rel_clean = rel.strip_prefix(".").unwrap_or(rel);
        let mut best: Option<(usize, usize)> = None;
        for (idx, rec) in syncs.iter().enumerate() {
            let child_path = Path::new(&rec.child_rel_path);
            let child_clean = child_path.strip_prefix(".").unwrap_or(child_path);
            if child_clean.as_os_str().is_empty() {
                continue;
            }
            if rel_clean == child_clean || rel_clean.starts_with(child_clean) {
                let depth = child_clean.components().count();
                if best.is_none_or(|(best_depth, _)| depth > best_depth) {
                    best = Some((depth, idx));
                }
            }
        }
        if let Some((_, matched_idx)) = best {
            return Some(matched_idx);
        }
    }

    if !has_rel_dir && !bundle.trip_folder_name.is_empty() {
        return syncs
            .iter()
            .position(|r| r.child_rel_path == bundle.trip_folder_name);
    }

    None
}

fn row_matches_filter(
    row: &CatalogRow,
    filter: &CatalogFilter,
    query_norm: Option<&str>,
    species_norm: Option<&str>,
    subdir_norm: Option<&str>,
) -> bool {
    if filter.routing_tier.is_some_and(|t| row.routing_tier != t) {
        return false;
    }
    if filter.review_state.is_some_and(|s| row.review_state != s) {
        return false;
    }
    if filter
        .human_reviewed
        .is_some_and(|want| row.is_human_reviewed() != want)
    {
        return false;
    }
    if filter
        .category
        .as_ref()
        .is_some_and(|cat| &row.category != cat)
    {
        return false;
    }
    if filter
        .evicted_only
        .is_some_and(|want| row.is_evicted != want)
    {
        return false;
    }
    if let Some(target_species) = species_norm {
        if row.assigned_species.to_lowercase() != target_species
            && row.assigned_species_slug.to_lowercase() != target_species
        {
            return false;
        }
    }
    if let Some(target_sub) = subdir_norm {
        let matches_sub = row.subdirectory.as_deref().is_some_and(|sub| {
            let sub_clean = sub.trim_matches('/');
            Path::new(sub_clean) == Path::new(target_sub)
                || Path::new(sub_clean).starts_with(Path::new(target_sub))
        });
        if !matches_sub {
            return false;
        }
    }
    if let Some(q) = query_norm {
        return row_matches_query(row, q);
    }
    true
}

fn row_matches_query(row: &CatalogRow, query_lower: &str) -> bool {
    if row.assigned_species.to_lowercase().contains(query_lower)
        || row
            .assigned_species_slug
            .to_lowercase()
            .contains(query_lower)
        || row.original_stem.to_lowercase().contains(query_lower)
        || row.trip_folder_name.to_lowercase().contains(query_lower)
    {
        return true;
    }
    if row
        .scientific_name
        .as_deref()
        .is_some_and(|s| s.to_lowercase().contains(query_lower))
    {
        return true;
    }
    if row
        .location_name
        .as_deref()
        .is_some_and(|l| l.to_lowercase().contains(query_lower))
    {
        return true;
    }
    if row
        .subdirectory
        .as_deref()
        .is_some_and(|s| s.to_lowercase().contains(query_lower))
    {
        return true;
    }
    row.primary_image
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|f| f.to_lowercase().contains(query_lower))
}

fn compare_rows(a: &CatalogRow, b: &CatalogRow, sort: CatalogSort) -> Ordering {
    match sort {
        CatalogSort::CaptureDateDesc => match (a.capture_timestamp_ms, b.capture_timestamp_ms) {
            (Some(ta), Some(tb)) => tb.cmp(&ta).then_with(|| compare_filename_asc(a, b)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => compare_filename_asc(a, b),
        },
        CatalogSort::CaptureDateAsc => compare_capture_asc(a, b),
        CatalogSort::ConfidenceDesc => b
            .confidence
            .total_cmp(&a.confidence)
            .then_with(|| compare_filename_asc(a, b)),
        CatalogSort::ConfidenceAsc => a
            .confidence
            .total_cmp(&b.confidence)
            .then_with(|| compare_filename_asc(a, b)),
        CatalogSort::SpeciesAsc => a
            .assigned_species
            .to_lowercase()
            .cmp(&b.assigned_species.to_lowercase())
            .then_with(|| compare_filename_asc(a, b)),
        CatalogSort::FilenameAsc => compare_filename_asc(a, b),
    }
}

fn compare_capture_asc(a: &CatalogRow, b: &CatalogRow) -> Ordering {
    match (a.capture_timestamp_ms, b.capture_timestamp_ms) {
        (Some(ta), Some(tb)) => ta.cmp(&tb).then_with(|| compare_filename_asc(a, b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => compare_filename_asc(a, b),
    }
}

fn compare_filename_asc(a: &CatalogRow, b: &CatalogRow) -> Ordering {
    a.original_stem
        .cmp(&b.original_stem)
        .then_with(|| a.bundle_id.cmp(&b.bundle_id))
}
