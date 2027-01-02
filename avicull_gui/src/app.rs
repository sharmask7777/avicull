//! Root Hybrid A + C GPUI workspace shell for `avicull_gui`.
//!
//! Coordinates the title bar, collapsible left sidebar, active view slot,
//! collapsible right inspector slot, bottom status bar, `⌘K` Command Palette,
//! error banner, and clean placeholder hooks for Tasks 8–10.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use avicull::catalog::resolve_manifest_db_path;
use avicull::catalog::service::{CatalogSnapshot, HtmlSyncCoordinator};
use avicull::cli_descriptors::{all_command_descriptors, CommandDescriptor, CommandId};
use avicull::cli_runtime::{render_models_status, render_report, run_command_with_progress};
use avicull::db::ManifestDb;
use avicull::help::HelpTopic;
use avicull::location::gazetteer::GazetteerEngine;
use avicull::location::resolver::{resolve_from_override, ResolvedLocation};
use avicull::organizer::preview_reclassify;
use avicull::organizer::reclassify::ReclassifyDiffRow;
use avicull::organizer::rollup_sync::{
    apply_bundle_correction_ext, apply_bundle_validation_ext, apply_location_ext,
    revert_edit_undo_entries_report, revert_location_entries_report, BundleUndoEntry, EditOptions,
    EditOutcome, LocationOutcome, LocationUndoEntry, UndoRevertReport,
};
use avicull::organizer::taxonomy_search::TaxonomyIndex;
use avicull::storage::cloud::{hydrate_dataless_files, HydrationStats};
use avicull::types::{
    AssetBundle, AssetCategory, BundleDecision, CancelToken, OrganizationMode, OrganizeConfig,
    ProgressEvent, ProgressSink, RenderCatalogConfig, ReviewState, RoutingTier,
};
use avicull::update::check_latest_release_readonly;
use gpui::{
    div, prelude::*, px, rgba, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    PathPromptOptions, SharedString, Window, WindowAppearance,
};

use crate::action_sheet::{
    build_cli_command, render_action_sheet, should_reload_after_command, ActionProgress,
    ActionSheetState, ReportTableRow,
};
use crate::catalog_grid::{render_catalog_grid, CatalogGridState, StatusFilter};
use crate::help_view::{render_help_view, HelpViewState};
use crate::inspector::{render_inspector, InspectorState};
use crate::loupe::render_loupe;
use crate::os_open::{open_path_in_default_app, open_url, reveal_in_finder};
use crate::palette::{render_palette_overlay, CommandPalette, PaletteItem, PaletteItemKind};
use crate::prefs::{GuiPrefs, PrefsWriter};
use crate::secondary_views::{
    render_evicted_files_view, render_locations_view, render_review_diff_view,
    render_species_tally_view, EvictedFilesState, LocationTargetScope, LocationsState,
    ReviewDiffState, SpeciesTallyState,
};
use crate::sidebar::render_sidebar;
use crate::texture_cache::TextureCache;
use crate::theme::ThemePalette;

/// Debounce duration for background HTML regeneration after rapid curation edits.
pub const HTML_SYNC_DEBOUNCE: Duration = Duration::from_secs(2);

/// Default window width used when persisted size is absent or invalid.
pub const DEFAULT_WINDOW_WIDTH: f32 = 1280.0;
/// Default window height used when persisted size is absent or invalid.
pub const DEFAULT_WINDOW_HEIGHT: f32 = 800.0;
/// Minimum valid persisted window width.
pub const MIN_WINDOW_WIDTH: f32 = 800.0;
/// Minimum valid persisted window height.
pub const MIN_WINDOW_HEIGHT: f32 = 500.0;
const MAX_RECENT_ARCHIVES: usize = 12;
const MAX_TOASTS: usize = 5;

/// Validates a persisted window size, falling back to `1280×800` if non-finite or too small.
#[must_use]
pub fn sanitize_window_size(window_size: Option<(f32, f32)>) -> (f32, f32) {
    match window_size {
        Some((w, h))
            if w.is_finite()
                && h.is_finite()
                && w >= MIN_WINDOW_WIDTH
                && h >= MIN_WINDOW_HEIGHT =>
        {
            (w, h)
        }
        _ => (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT),
    }
}

/// Active primary workspace view inside the center canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveView {
    #[default]
    CatalogGrid,
    NeedsReview,
    SpeciesTally,
    ReviewDiff,
    EvictedFiles,
    Locations,
    HelpGuide,
}

impl ActiveView {
    /// All views in sidebar display order.
    pub const ALL: &'static [Self] = &[
        Self::CatalogGrid,
        Self::NeedsReview,
        Self::SpeciesTally,
        Self::ReviewDiff,
        Self::EvictedFiles,
        Self::Locations,
        Self::HelpGuide,
    ];

    /// Short display label used in the sidebar and command palette.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CatalogGrid => "Catalog Grid",
            Self::NeedsReview => "Needs Review",
            Self::SpeciesTally => "Species Tally",
            Self::ReviewDiff => "Review Diff",
            Self::EvictedFiles => "Evicted Files",
            Self::Locations => "Locations",
            Self::HelpGuide => "Help Guide",
        }
    }

    /// Concise description used in the command palette and placeholder views.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::CatalogGrid => "Browse all catalog bundles in a virtualized photo grid.",
            Self::NeedsReview => "Focus on low-confidence items awaiting rapid validation.",
            Self::SpeciesTally => "Aggregate species counts with confirmed vs. review breakdown.",
            Self::ReviewDiff => "Non-mutating preview of proposed reclassification changes.",
            Self::EvictedFiles => "Inspect cloud-evicted SF_DATALESS assets and hydrate locally.",
            Self::Locations => "Manage trip, directory, and bundle GPS/location overrides.",
            Self::HelpGuide => "Searchable user manual covering all 9 built-in help topics.",
        }
    }

    /// Stable identifier slug for element IDs.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::CatalogGrid => "catalog-grid",
            Self::NeedsReview => "needs-review",
            Self::SpeciesTally => "species-tally",
            Self::ReviewDiff => "review-diff",
            Self::EvictedFiles => "evicted-files",
            Self::Locations => "locations",
            Self::HelpGuide => "help-guide",
        }
    }
}

/// Severity level for status-bar toast notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// Single toast entry displayed in the bottom status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastItem {
    /// Monotonic identifier used for dismissal.
    pub id: u64,
    /// Visual severity.
    pub level: ToastLevel,
    /// Concise status line.
    pub message: String,
    /// Optional extra detail text.
    pub detail: Option<String>,
}

/// Progress state for an active background job shown in the bottom status bar.
#[derive(Debug, Clone)]
pub struct ActiveJob {
    /// Short user-facing job title.
    pub label: String,
    /// Current pipeline stage identifier.
    pub stage: String,
    /// Completed items in the current stage.
    pub current: usize,
    /// Optional total item count.
    pub total: Option<usize>,
    /// Latest progress message.
    pub message: String,
    /// Cooperative cancellation handle wired to the status bar Cancel button.
    pub cancel: CancelToken,
}

/// Open high-resolution Loupe state (hook for Tasks 8–9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoupeState {
    /// Unique bundle identifier open in the Loupe.
    pub bundle_id: String,
    /// Snapshot row index for keyboard stepping.
    pub row_index: usize,
}

/// Live counts displayed in the left sidebar view badges.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ViewCounts {
    /// Total bundles in the active archive snapshot.
    pub total: usize,
    /// Bundles routed as [`RoutingTier::NeedsReview`].
    pub needs_review: usize,
    /// Distinct species in [`CatalogSnapshot::species_tally`].
    pub species: usize,
    /// Bundles flagged cloud-evicted (`SF_DATALESS`).
    pub evicted: usize,
    /// Whether the active archive is a parent rollup with `parent_child_sync` records.
    pub has_rollup: bool,
}

type LocationBatchResult = (Vec<(String, LocationOutcome)>, Option<String>);

/// Maximum number of distinct dirty catalog roots tracked before the coldest root is evicted.
pub const MAX_PENDING_DIRTY_ROOTS: usize = 64;
/// Bounded time budget for best-effort shutdown cleanup inside GPUI's quit window.
const QUIT_SHUTDOWN_BUDGET: Duration = Duration::from_millis(180);

/// Bounded FIFO queue of worker-recorded dirty catalog roots awaiting UI acknowledgment.
#[derive(Debug, Default)]
pub struct PendingDirtyRoots {
    roots: Vec<PathBuf>,
}

impl PendingDirtyRoots {
    /// Records deduplicated dirty roots, evicting the coldest entry on overflow so newly dirty
    /// catalogs are never dropped.
    pub fn record(&mut self, roots: &[PathBuf]) {
        for root in roots {
            if root.as_os_str().is_empty() || self.roots.iter().any(|existing| existing == root) {
                continue;
            }
            if self.roots.len() >= MAX_PENDING_DIRTY_ROOTS {
                self.roots.remove(0);
            }
            self.roots.push(root.clone());
        }
    }

    /// Atomically removes and returns all queued roots.
    pub fn take(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.roots)
    }

    /// Number of queued dirty roots.
    #[must_use]
    pub fn len(&self) -> usize {
        self.roots.len()
    }

    /// Returns `true` when no dirty roots are queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }
}
const MAX_HTML_SYNC_RETRY_DELAY: Duration = Duration::from_secs(32);

#[derive(Debug, Clone)]
struct DiffSkip {
    bundle_id: String,
    reason: String,
}

#[derive(Debug, Default)]
struct DiffApplyOutcome {
    outcomes: Vec<EditOutcome>,
    skipped: Vec<DiffSkip>,
    error: Option<String>,
}

#[derive(Debug, Default)]
struct CombinedUndoOutcome {
    edit_report: Option<UndoRevertReport>,
    location_report: Option<UndoRevertReport>,
    location_not_attempted: bool,
    transport_error: Option<String>,
}

impl CombinedUndoOutcome {
    fn reverted_edit_indices(&self) -> &[usize] {
        self.edit_report
            .as_ref()
            .map_or(&[], |report| report.reverted_indices.as_slice())
    }

    fn reverted_location_indices(&self) -> &[usize] {
        self.location_report
            .as_ref()
            .map_or(&[], |report| report.reverted_indices.as_slice())
    }

    fn reverted_count(&self) -> usize {
        self.reverted_edit_indices().len() + self.reverted_location_indices().len()
    }

    fn failures(&self) -> Vec<String> {
        let mut failures = Vec::new();
        if let Some(report) = &self.edit_report {
            failures.extend(report.failures.iter().map(|f| f.message.clone()));
        }
        if let Some(report) = &self.location_report {
            failures.extend(report.failures.iter().map(|f| f.message.clone()));
        }
        if let Some(err) = &self.transport_error {
            failures.push(err.clone());
        }
        if self.location_not_attempted {
            failures.push(
                "location undo was not attempted after an edit undo transport failure".to_string(),
            );
        }
        failures
    }
}

fn render_catalog_root(root: &std::path::Path) -> std::result::Result<(), String> {
    let cfg = RenderCatalogConfig {
        input: root.to_path_buf(),
        output_file: None,
        trip_name: None,
        mode: None,
        no_thumbnails: false,
    };
    avicull::organizer::render_catalog_standalone(&cfg)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn render_catalog_roots(roots: &[PathBuf]) -> (Vec<PathBuf>, Vec<(PathBuf, String)>) {
    let mut rendered = Vec::with_capacity(roots.len());
    let mut failed = Vec::new();
    for root in roots {
        match render_catalog_root(root) {
            Ok(()) => rendered.push(root.clone()),
            Err(err) => failed.push((root.clone(), err)),
        }
    }
    (rendered, failed)
}

/// Computes bounded exponential backoff for failed background HTML regeneration retries.
#[must_use]
pub fn html_retry_delay(attempt: u32) -> Duration {
    let exponent = attempt.saturating_sub(1).min(4);
    let multiplier = 1u32.checked_shl(exponent).unwrap_or(16);
    HTML_SYNC_DEBOUNCE
        .saturating_mul(multiplier)
        .min(MAX_HTML_SYNC_RETRY_DELAY)
}

/// Captured row display location used to restore optimistic state after location undo.
#[derive(Debug, Clone)]
struct RowLocationSnapshot {
    bundle_id: String,
    location_name: Option<String>,
    location_source: Option<String>,
}

/// One undoable batch of curation edits and/or location overrides.
#[derive(Debug, Clone, Default)]
pub struct UndoBatch {
    /// Curation edit undo entries.
    pub edits: Vec<BundleUndoEntry>,
    /// Location override undo entries.
    pub locations: Vec<LocationUndoEntry>,
    prior_rows: Vec<RowLocationSnapshot>,
    prior_bundle_locations: Vec<(String, Option<ResolvedLocation>)>,
    prior_directory_locations: Vec<(String, Option<ResolvedLocation>)>,
}

impl UndoBatch {
    /// Total number of curated records touched by this batch.
    #[must_use]
    pub fn len(&self) -> usize {
        self.edits.len() + self.locations.len()
    }

    /// Returns `true` when the batch has no curation edits or location overrides.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.edits.is_empty() && self.locations.is_empty()
    }

    fn from_edits(edits: Vec<BundleUndoEntry>) -> Self {
        Self {
            edits,
            ..Self::default()
        }
    }

    fn with_locations(mut self, locations: Vec<LocationUndoEntry>) -> Self {
        self.locations = locations;
        self
    }

    fn push_prior_row(&mut self, row: &avicull::catalog::service::CatalogRow) {
        if self
            .prior_rows
            .iter()
            .any(|captured| captured.bundle_id == row.bundle_id)
        {
            return;
        }
        self.prior_rows.push(RowLocationSnapshot {
            bundle_id: row.bundle_id.clone(),
            location_name: row.location_name.clone(),
            location_source: row.location_source.clone(),
        });
    }
}

fn directory_matches_row(row: &avicull::catalog::service::CatalogRow, directory_key: &str) -> bool {
    directory_key == "."
        || row
            .subdirectory
            .as_deref()
            .is_some_and(|s| s == directory_key || s.starts_with(&format!("{directory_key}/")))
        || row.trip_folder_name == directory_key
}

fn is_exif_gps_row(row: &avicull::catalog::service::CatalogRow) -> bool {
    row.location_source.as_deref() == Some("ExifGps")
}

fn whole_trip_target_keys(snap: &CatalogSnapshot) -> Vec<String> {
    let mut keys = Vec::new();
    for row in &snap.rows {
        let key = row.trip_folder_name.trim();
        if !key.is_empty() && !keys.iter().any(|existing| existing == key) {
            keys.push(key.to_string());
        }
    }
    keys
}

enum DbWriteJob {
    Validate {
        manifest_path: PathBuf,
        operating_root: PathBuf,
        mode: OrganizationMode,
        bundle_id: String,
        propagate_burst: bool,
        reply: mpsc::Sender<std::result::Result<EditOutcome, String>>,
    },
    ValidateBatch {
        manifest_path: PathBuf,
        operating_root: PathBuf,
        mode: OrganizationMode,
        bundle_ids: Vec<String>,
        reply: mpsc::Sender<(Vec<EditOutcome>, Option<String>)>,
    },
    Correct {
        manifest_path: PathBuf,
        operating_root: PathBuf,
        mode: OrganizationMode,
        bundle_id: String,
        category: String,
        new_species: String,
        propagate_burst: bool,
        reply: mpsc::Sender<std::result::Result<EditOutcome, String>>,
    },
    CorrectBatch {
        manifest_path: PathBuf,
        operating_root: PathBuf,
        mode: OrganizationMode,
        bundle_ids: Vec<String>,
        category: String,
        new_species: String,
        reply: mpsc::Sender<(Vec<EditOutcome>, Option<String>)>,
    },
    Undo {
        entries: Vec<BundleUndoEntry>,
        reply: mpsc::Sender<UndoRevertReport>,
    },
    UndoLocation {
        entries: Vec<LocationUndoEntry>,
        reply: mpsc::Sender<UndoRevertReport>,
    },
    SetLocation {
        manifest_path: PathBuf,
        directory_key: String,
        file_target: Option<String>,
        resolved: ResolvedLocation,
        reply: mpsc::Sender<std::result::Result<LocationOutcome, String>>,
    },
    SetLocationBatch {
        manifest_path: PathBuf,
        targets: Vec<(String, String)>,
        resolved: ResolvedLocation,
        reply: mpsc::Sender<LocationBatchResult>,
    },
    SetDirectoryBatch {
        manifest_path: PathBuf,
        directory_keys: Vec<String>,
        resolved: ResolvedLocation,
        reply: mpsc::Sender<LocationBatchResult>,
    },
    ApplyDiffBatch {
        manifest_path: PathBuf,
        operating_root: PathBuf,
        mode: OrganizationMode,
        rows: Vec<ReclassifyDiffRow>,
        reply: mpsc::Sender<DiffApplyOutcome>,
    },
    FlushBarrier {
        reply: mpsc::Sender<()>,
    },
    #[cfg(test)]
    Block {
        entered: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    },
}

fn record_dirty_roots(pending: &Arc<Mutex<PendingDirtyRoots>>, roots: &[PathBuf]) {
    if roots.is_empty() {
        return;
    }
    if let Ok(mut guard) = pending.lock() {
        guard.record(roots);
    }
}

fn spawn_db_writer(pending_dirty_roots: Arc<Mutex<PendingDirtyRoots>>) -> mpsc::Sender<DbWriteJob> {
    let (tx, rx) = mpsc::channel::<DbWriteJob>();
    let _ = thread::Builder::new()
        .name("avicull-db-writer".to_string())
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                match job {
                    DbWriteJob::Validate {
                        manifest_path,
                        operating_root,
                        mode,
                        bundle_id,
                        propagate_burst,
                        reply,
                    } => {
                        let res = ManifestDb::open(&manifest_path)
                            .and_then(|db| {
                                apply_bundle_validation_ext(
                                    &db,
                                    &operating_root,
                                    mode,
                                    &bundle_id,
                                    None,
                                    EditOptions {
                                        no_prompt: true,
                                        refresh_catalog: false,
                                        propagate_burst,
                                    },
                                )
                            })
                            .map_err(|e| e.to_string());
                        if let Ok(ref outcome) = res {
                            record_dirty_roots(&pending_dirty_roots, &outcome.dirty_catalog_roots);
                        }
                        let _ = reply.send(res);
                    }
                    DbWriteJob::ValidateBatch {
                        manifest_path,
                        operating_root,
                        mode,
                        bundle_ids,
                        reply,
                    } => {
                        let (mut outcomes, mut err_out) =
                            (Vec::with_capacity(bundle_ids.len()), None);
                        match ManifestDb::open(&manifest_path) {
                            Ok(db) => {
                                for bundle_id in bundle_ids {
                                    match apply_bundle_validation_ext(
                                        &db,
                                        &operating_root,
                                        mode,
                                        &bundle_id,
                                        None,
                                        EditOptions {
                                            no_prompt: true,
                                            refresh_catalog: false,
                                            propagate_burst: false,
                                        },
                                    ) {
                                        Ok(outcome) => {
                                            record_dirty_roots(
                                                &pending_dirty_roots,
                                                &outcome.dirty_catalog_roots,
                                            );
                                            outcomes.push(outcome);
                                        }
                                        Err(e) => {
                                            err_out = Some(e.to_string());
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(e) => err_out = Some(e.to_string()),
                        }
                        let _ = reply.send((outcomes, err_out));
                    }
                    DbWriteJob::Correct {
                        manifest_path,
                        operating_root,
                        mode,
                        bundle_id,
                        category,
                        new_species,
                        propagate_burst,
                        reply,
                    } => {
                        let res = ManifestDb::open(&manifest_path)
                            .and_then(|db| {
                                apply_bundle_correction_ext(
                                    &db,
                                    &operating_root,
                                    mode,
                                    &bundle_id,
                                    &category,
                                    &new_species,
                                    None,
                                    EditOptions {
                                        no_prompt: true,
                                        refresh_catalog: false,
                                        propagate_burst,
                                    },
                                )
                            })
                            .map_err(|e| e.to_string());
                        if let Ok(ref outcome) = res {
                            record_dirty_roots(&pending_dirty_roots, &outcome.dirty_catalog_roots);
                        }
                        let _ = reply.send(res);
                    }
                    DbWriteJob::CorrectBatch {
                        manifest_path,
                        operating_root,
                        mode,
                        bundle_ids,
                        category,
                        new_species,
                        reply,
                    } => {
                        let (mut outcomes, mut err_out) =
                            (Vec::with_capacity(bundle_ids.len()), None);
                        match ManifestDb::open(&manifest_path) {
                            Ok(db) => {
                                for bundle_id in bundle_ids {
                                    match apply_bundle_correction_ext(
                                        &db,
                                        &operating_root,
                                        mode,
                                        &bundle_id,
                                        &category,
                                        &new_species,
                                        None,
                                        EditOptions {
                                            no_prompt: true,
                                            refresh_catalog: false,
                                            propagate_burst: false,
                                        },
                                    ) {
                                        Ok(outcome) => {
                                            record_dirty_roots(
                                                &pending_dirty_roots,
                                                &outcome.dirty_catalog_roots,
                                            );
                                            outcomes.push(outcome);
                                        }
                                        Err(e) => {
                                            err_out = Some(e.to_string());
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(e) => err_out = Some(e.to_string()),
                        }
                        let _ = reply.send((outcomes, err_out));
                    }
                    DbWriteJob::Undo { entries, reply } => {
                        let report = revert_edit_undo_entries_report(&entries);
                        record_dirty_roots(&pending_dirty_roots, &report.dirty_roots);
                        let _ = reply.send(report);
                    }
                    DbWriteJob::UndoLocation { entries, reply } => {
                        let report = revert_location_entries_report(&entries);
                        record_dirty_roots(&pending_dirty_roots, &report.dirty_roots);
                        let _ = reply.send(report);
                    }
                    DbWriteJob::SetLocation {
                        manifest_path,
                        directory_key,
                        file_target,
                        resolved,
                        reply,
                    } => {
                        let res = ManifestDb::open(&manifest_path)
                            .and_then(|db| {
                                apply_location_ext(
                                    &db,
                                    &manifest_path,
                                    &directory_key,
                                    file_target.as_deref(),
                                    &resolved,
                                    EditOptions {
                                        no_prompt: true,
                                        refresh_catalog: false,
                                        propagate_burst: false,
                                    },
                                )
                            })
                            .map_err(|e| e.to_string());
                        if let Ok(ref outcome) = res {
                            record_dirty_roots(&pending_dirty_roots, &outcome.dirty_catalog_roots);
                        }
                        let _ = reply.send(res);
                    }
                    DbWriteJob::SetLocationBatch {
                        manifest_path,
                        targets,
                        resolved,
                        reply,
                    } => {
                        let mut outcomes = Vec::with_capacity(targets.len());
                        let mut err_out = None;
                        match ManifestDb::open(&manifest_path) {
                            Ok(db) => {
                                for (directory_key, bundle_id) in targets {
                                    match apply_location_ext(
                                        &db,
                                        &manifest_path,
                                        &directory_key,
                                        Some(bundle_id.as_str()),
                                        &resolved,
                                        EditOptions {
                                            no_prompt: true,
                                            refresh_catalog: false,
                                            propagate_burst: false,
                                        },
                                    ) {
                                        Ok(outcome) => {
                                            record_dirty_roots(
                                                &pending_dirty_roots,
                                                &outcome.dirty_catalog_roots,
                                            );
                                            outcomes.push((bundle_id, outcome));
                                        }
                                        Err(e) => {
                                            err_out = Some(e.to_string());
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(e) => err_out = Some(e.to_string()),
                        }
                        let _ = reply.send((outcomes, err_out));
                    }
                    DbWriteJob::SetDirectoryBatch {
                        manifest_path,
                        directory_keys,
                        resolved,
                        reply,
                    } => {
                        let mut outcomes = Vec::with_capacity(directory_keys.len());
                        let mut err_out = None;
                        match ManifestDb::open(&manifest_path) {
                            Ok(db) => {
                                for directory_key in directory_keys {
                                    match apply_location_ext(
                                        &db,
                                        &manifest_path,
                                        &directory_key,
                                        None,
                                        &resolved,
                                        EditOptions {
                                            no_prompt: true,
                                            refresh_catalog: false,
                                            propagate_burst: false,
                                        },
                                    ) {
                                        Ok(outcome) => {
                                            record_dirty_roots(
                                                &pending_dirty_roots,
                                                &outcome.dirty_catalog_roots,
                                            );
                                            outcomes.push((directory_key, outcome));
                                        }
                                        Err(e) => {
                                            err_out = Some(e.to_string());
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(e) => err_out = Some(e.to_string()),
                        }
                        let _ = reply.send((outcomes, err_out));
                    }
                    DbWriteJob::ApplyDiffBatch {
                        manifest_path,
                        operating_root,
                        mode,
                        rows,
                        reply,
                    } => {
                        let mut result = DiffApplyOutcome {
                            outcomes: Vec::with_capacity(rows.len()),
                            ..DiffApplyOutcome::default()
                        };
                        match ManifestDb::open(&manifest_path) {
                            Ok(db) => {
                                for row in rows {
                                    if row.is_human_reviewed {
                                        result.skipped.push(DiffSkip {
                                            bundle_id: row.bundle_id,
                                            reason: "row was already human-reviewed".to_string(),
                                        });
                                        continue;
                                    }
                                    if row.missing_embedding {
                                        result.skipped.push(DiffSkip {
                                            bundle_id: row.bundle_id,
                                            reason: "row has no embedding".to_string(),
                                        });
                                        continue;
                                    }
                                    if !row.changed {
                                        result.skipped.push(DiffSkip {
                                            bundle_id: row.bundle_id,
                                            reason: "row is unchanged".to_string(),
                                        });
                                        continue;
                                    }
                                    let live = match db.get_bundle_by_id(&row.bundle_id) {
                                        Ok(Some(pair)) => pair,
                                        Ok(None) => {
                                            result.skipped.push(DiffSkip {
                                                bundle_id: row.bundle_id,
                                                reason: "bundle no longer exists".to_string(),
                                            });
                                            continue;
                                        }
                                        Err(e) => {
                                            result.error = Some(e.to_string());
                                            break;
                                        }
                                    };
                                    let (live_decision, _) = live;
                                    if !row.matches_live(&live_decision) {
                                        result.skipped.push(DiffSkip {
                                            bundle_id: row.bundle_id,
                                            reason: "row changed since preview".to_string(),
                                        });
                                        continue;
                                    }
                                    match apply_bundle_correction_ext(
                                        &db,
                                        &operating_root,
                                        mode,
                                        &row.bundle_id,
                                        row.proposed_category.as_str(),
                                        &row.proposed_species_slug.replace('_', " "),
                                        None,
                                        EditOptions {
                                            no_prompt: true,
                                            refresh_catalog: false,
                                            propagate_burst: false,
                                        },
                                    ) {
                                        Ok(outcome) => {
                                            record_dirty_roots(
                                                &pending_dirty_roots,
                                                &outcome.dirty_catalog_roots,
                                            );
                                            result.outcomes.push(outcome);
                                        }
                                        Err(e) => {
                                            result.error = Some(e.to_string());
                                            break;
                                        }
                                    }
                                }
                            }
                            Err(e) => result.error = Some(e.to_string()),
                        }
                        let _ = reply.send(result);
                    }
                    #[cfg(test)]
                    DbWriteJob::Block { entered, release } => {
                        let _ = entered.send(());
                        let _ = release.recv();
                    }
                    DbWriteJob::FlushBarrier { reply } => {
                        let _ = reply.send(());
                    }
                }
            }
        });
    tx
}

/// Root GPUI entity for the `avicull` Hybrid A + C desktop shell.
pub struct AvicullApp {
    /// Persisted UI layout and session preferences.
    pub prefs: GuiPrefs,
    /// Active loaded catalog snapshot (pure read-model from `avicull`).
    pub snapshot: Option<Arc<CatalogSnapshot>>,
    /// Active archive root directory path.
    pub active_archive: Option<PathBuf>,
    /// Active workspace view displayed in the center canvas.
    pub active_view: ActiveView,
    /// Currently open CLI action sheet identifier, if any.
    pub active_action_sheet: Option<CommandId>,
    /// Interactive state for the active descriptor-driven CLI action sheet.
    pub action_sheet: Option<ActionSheetState>,
    /// Currently open Loupe state, if any.
    pub loupe: Option<LoupeState>,
    /// Virtualized catalog grid state (filters, sort, selection, scroll).
    pub grid: CatalogGridState,
    /// Collapsible right rapid-curation inspector state.
    pub inspector: InspectorState,
    /// Embedded taxonomy search index loaded asynchronously off the UI thread.
    pub taxonomy: Option<Arc<TaxonomyIndex>>,
    /// Fuzzy `⌘K` Command Palette state.
    pub palette: CommandPalette,
    /// Searchable Help Guide state covering all 9 `HelpTopic` manuals.
    pub help_state: HelpViewState,
    /// `Species Tally` view state (search, sort, category filter, selected species).
    pub species_tally: SpeciesTallyState,
    /// Non-mutating `Review Diff` preview view state.
    pub review_diff: ReviewDiffState,
    /// `Locations` override view state.
    pub locations: LocationsState,
    /// `Evicted Files` cloud hydration view state.
    pub evicted: EvictedFilesState,
    /// Lazily loaded embedded gazetteer for location resolution.
    pub gazetteer: Option<Arc<GazetteerEngine>>,
    /// Bounded toast queue shown in the bottom status bar.
    pub toasts: VecDeque<ToastItem>,
    /// Persistent non-blocking error banner shown beneath the title bar.
    pub error_banner: Option<String>,
    /// Active background operation progress & cancel handle.
    pub active_job: Option<ActiveJob>,
    /// In-session undo stack populated by instant curation and location edits.
    pub undo_stack: Vec<UndoBatch>,
    /// Debounced HTML regeneration coordinator shared across edits.
    pub html_sync: HtmlSyncCoordinator,
    /// Bounded LRU cache for grid thumbnail textures.
    pub grid_cache: Arc<TextureCache>,
    /// Bounded LRU cache for high-resolution loupe textures.
    pub loupe_cache: Arc<TextureCache>,
    /// Active CLI command descriptors derived from `clap`.
    pub commands: Vec<CommandDescriptor>,
    /// Clamped left sidebar width in logical pixels (`200..=240`).
    pub sidebar_width: f32,
    /// Whether an asynchronous archive load is currently in flight.
    pub is_loading_archive: bool,
    /// Root keyboard focus handle.
    pub focus_handle: FocusHandle,
    next_toast_id: u64,
    archive_load_gen: u64,
    html_debounce_gen: u64,
    review_diff_version: u64,
    action_job_gen: u64,
    /// Receiver signaled by the active action-sheet worker thread when it exits.
    pub action_worker_done: Option<mpsc::Receiver<()>>,
    /// Previously superseded but still-live action worker receivers retained until quit.
    retired_action_worker_done: Vec<mpsc::Receiver<()>>,
    html_sync_retries: HashMap<PathBuf, u32>,
    db_writer: mpsc::Sender<DbWriteJob>,
    pending_dirty_roots: Arc<Mutex<PendingDirtyRoots>>,
    persist_prefs: bool,
    prefs_writer: Option<Arc<PrefsWriter>>,
    is_quitting: bool,
}

impl AvicullApp {
    /// Constructs a new root shell loading persisted preferences from disk.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::with_prefs(GuiPrefs::load(), true, cx)
    }

    /// Constructs a root shell with explicit preferences and optional disk persistence.
    ///
    /// Headless tests pass `persist = false` to avoid modifying user preferences on disk.
    pub fn with_prefs(prefs: GuiPrefs, persist: bool, cx: &mut Context<Self>) -> Self {
        let prefs_writer = if persist {
            PrefsWriter::spawn_default().map(Arc::new)
        } else {
            None
        };
        Self::with_prefs_and_writer(prefs, persist, prefs_writer, cx)
    }

    /// Constructs a root shell persisting preferences to an explicit file path.
    ///
    /// Used by headless wiring tests and embedders that need an isolated prefs file.
    pub fn with_prefs_file(prefs: GuiPrefs, prefs_path: PathBuf, cx: &mut Context<Self>) -> Self {
        let prefs_writer = Some(Arc::new(PrefsWriter::spawn(prefs_path)));
        Self::with_prefs_and_writer(prefs, true, prefs_writer, cx)
    }

    fn with_prefs_and_writer(
        prefs: GuiPrefs,
        persist: bool,
        prefs_writer: Option<Arc<PrefsWriter>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let commands = all_command_descriptors();
        let palette = CommandPalette::new(&commands);
        let sidebar_width = prefs.left_width.clamp(200.0, 240.0);
        let pending_dirty_roots = Arc::new(Mutex::new(PendingDirtyRoots::default()));
        let db_writer = spawn_db_writer(Arc::clone(&pending_dirty_roots));

        let tax_task = cx
            .background_executor()
            .spawn(async move { Arc::new(TaxonomyIndex::load_embedded()) });
        cx.spawn(async move |this, cx| {
            let idx = tax_task.await;
            let _ = this.update(cx, |app, cx| {
                app.taxonomy = Some(idx);
                if app.inspector.species_input_focused {
                    app.inspector.refresh_suggestions(app.taxonomy.as_deref());
                }
                cx.notify();
            });
        })
        .detach();

        let grid_cache = Arc::new(TextureCache::grid());
        let loupe_cache = Arc::new(TextureCache::loupe());

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(32))
                .await;
            let alive = this.update(cx, |app, cx| {
                if app.grid_cache.take_dirty() || app.loupe_cache.take_dirty() {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();

        Self {
            prefs,
            snapshot: None,
            active_archive: None,
            active_view: ActiveView::CatalogGrid,
            active_action_sheet: None,
            action_sheet: None,
            loupe: None,
            grid: CatalogGridState::default(),
            inspector: InspectorState::default(),
            taxonomy: None,
            palette,
            help_state: HelpViewState::default(),
            species_tally: SpeciesTallyState::default(),
            review_diff: ReviewDiffState::default(),
            locations: LocationsState::default(),
            evicted: EvictedFilesState::default(),
            gazetteer: None,
            toasts: VecDeque::new(),
            error_banner: None,
            active_job: None,
            undo_stack: Vec::new(),
            html_sync: HtmlSyncCoordinator::new(),
            grid_cache,
            loupe_cache,
            commands,
            sidebar_width,
            is_loading_archive: false,
            focus_handle: cx.focus_handle(),
            next_toast_id: 1,
            archive_load_gen: 0,
            html_debounce_gen: 0,
            review_diff_version: 0,
            action_job_gen: 0,
            action_worker_done: None,
            retired_action_worker_done: Vec::new(),
            html_sync_retries: HashMap::new(),
            db_writer,
            pending_dirty_roots,
            persist_prefs: persist,
            prefs_writer,
            is_quitting: false,
        }
    }

    fn track_action_worker_done(&mut self, done_rx: mpsc::Receiver<()>) {
        let mut retired = std::mem::take(&mut self.retired_action_worker_done);
        retired.retain(|done| matches!(done.try_recv(), Err(mpsc::TryRecvError::Empty)));
        if let Some(previous) = self.action_worker_done.replace(done_rx) {
            if matches!(previous.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                retired.push(previous);
            }
        }
        self.retired_action_worker_done = retired;
    }

    fn send_db_barrier(&self) -> Option<mpsc::Receiver<()>> {
        let (tx, rx) = mpsc::channel();
        self.db_writer
            .send(DbWriteJob::FlushBarrier { reply: tx })
            .ok()
            .map(|()| rx)
    }

    /// Loads an archive snapshot asynchronously off the UI thread via [`CatalogSnapshot::load`].
    ///
    /// Drains pending DB writes and flushes any dirty HTML catalogs on a background task before
    /// switching archives. Uses a monotonically increasing generation counter so slower
    /// superseded archive loads never overwrite a newer selection.
    pub fn open_archive(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self
            .action_sheet
            .as_ref()
            .is_some_and(|sheet| sheet.running && sheet.cancel.is_none())
        {
            self.push_toast(
                ToastLevel::Warning,
                "Cannot switch archives while a non-cancellable job is still running",
                None,
                cx,
            );
            return;
        }
        self.reset_operation_state();
        self.archive_load_gen = self.archive_load_gen.wrapping_add(1);
        let req_gen = self.archive_load_gen;
        self.error_banner = None;
        self.is_loading_archive = true;
        let barrier_rx = self.send_db_barrier();
        let mut dirty_roots = self.html_sync.take_due(Duration::ZERO);
        let pending_dirty_roots = Arc::clone(&self.pending_dirty_roots);
        let bg_path = path.clone();
        let load_task = cx.background_executor().spawn(async move {
            if let Some(rx) = barrier_rx {
                let _ = rx.recv_timeout(Duration::from_secs(10));
            }
            if let Ok(mut guard) = pending_dirty_roots.lock() {
                for root in guard.take() {
                    if !dirty_roots.contains(&root) {
                        dirty_roots.push(root);
                    }
                }
            }
            dirty_roots.sort();
            let (_rendered, failed_flush) = render_catalog_roots(&dirty_roots);
            let result = CatalogSnapshot::load(&bg_path, None).map_err(|e| e.to_string());
            (result, failed_flush)
        });
        cx.notify();

        cx.spawn(async move |this, cx| {
            let (result, failed_flush) = load_task.await;
            let _ = this.update(cx, |app, cx| {
                if app.is_quitting {
                    return;
                }
                for (root, _err) in &failed_flush {
                    app.html_sync.mark_dirty(root.clone());
                }
                if !failed_flush.is_empty() {
                    app.schedule_debounced_html_sync(cx);
                }
                if !failed_flush.is_empty() && app.archive_load_gen == req_gen {
                    let detail = failed_flush
                        .iter()
                        .map(|(root, err)| format!("{}: {err}", root.display()))
                        .collect::<Vec<_>>()
                        .join("; ");
                    app.push_toast(
                        ToastLevel::Error,
                        "Failed to flush HTML before switching archives",
                        Some(detail),
                        cx,
                    );
                }
                if app.archive_load_gen != req_gen {
                    app.absorb_dirty_and_reschedule(cx);
                    return;
                }
                app.apply_archive_load_result(path, result, cx);
                app.absorb_dirty_and_reschedule(cx);
            });
        })
        .detach();
    }

    /// Clears operation flags that could otherwise wedge controls across archive switches or
    /// failed loads. Cancels any active job, action-sheet worker, and drops stale pending state.
    fn reset_operation_state(&mut self) {
        self.review_diff.is_loading = false;
        self.review_diff.is_applying = false;
        self.locations.is_applying = false;
        self.evicted.is_hydrating = false;
        if let Some(job) = self.active_job.take() {
            job.cancel.cancel();
        }
        self.invalidate_action_sheet_job(
            "Cancelled during archive switch",
            "Archive switch while a job is still running",
        );
    }

    fn invalidate_action_sheet_job(&mut self, cancel_reason: &str, live_reason: &str) {
        self.action_job_gen = self.action_job_gen.wrapping_add(1);
        if let Some(sheet) = self.action_sheet.as_mut() {
            if let Some(token) = sheet.cancel.take() {
                token.cancel();
                if sheet.running {
                    sheet.running = false;
                    sheet.progress = None;
                    sheet.push_log(cancel_reason.to_string());
                }
            } else if sheet.running {
                sheet.running = false;
                sheet.progress = None;
                sheet.push_log(live_reason.to_string());
            }
        }
    }

    fn apply_archive_load_result(
        &mut self,
        path: PathBuf,
        result: std::result::Result<CatalogSnapshot, String>,
        cx: &mut Context<Self>,
    ) {
        self.is_loading_archive = false;
        self.reset_operation_state();
        match result {
            Ok(snap) => {
                let count = snap.rows.len();
                let mode = mode_badge_label(snap.mode);
                self.grid_cache.reset();
                self.loupe_cache.reset();
                let generation = self
                    .grid_cache
                    .current_generation()
                    .max(self.loupe_cache.current_generation());
                self.grid_cache.set_viewport_generation(generation);
                self.loupe_cache.set_viewport_generation(generation);
                self.grid = CatalogGridState::default();
                self.grid.viewport_generation = generation;
                self.grid.recompute(&snap);
                self.inspector = InspectorState::default();
                self.species_tally = SpeciesTallyState::default();
                self.review_diff = ReviewDiffState::default();
                self.locations = LocationsState::default();
                self.evicted = EvictedFilesState::default();
                self.snapshot = Some(Arc::new(snap));
                self.active_archive = Some(path.clone());
                self.error_banner = None;
                self.loupe = None;
                self.undo_stack.clear();
                self.record_recent_archive(path);
                self.push_toast(
                    ToastLevel::Success,
                    format!("Loaded {count} items ({mode})"),
                    None,
                    cx,
                );
                self.save_prefs_if_enabled();
                cx.notify();
            }
            Err(err) => {
                let msg = format!("Could not open archive '{}': {err}", path.display());
                self.error_banner = Some(msg.clone());
                self.push_toast(ToastLevel::Error, "Failed to open archive", Some(msg), cx);
                cx.notify();
            }
        }
    }

    /// Opens the native macOS folder picker and loads the chosen archive directory.
    pub fn prompt_open_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Archive Folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                app.open_archive(chosen, cx);
            });
        })
        .detach();
    }

    /// Dismisses the persistent error banner.
    pub fn dismiss_error_banner(&mut self, cx: &mut Context<Self>) {
        self.error_banner = None;
        cx.notify();
    }

    /// Pushes a status-bar toast notification onto the bounded queue.
    pub fn push_toast(
        &mut self,
        level: ToastLevel,
        message: impl Into<String>,
        detail: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1);
        self.toasts.push_back(ToastItem {
            id,
            level,
            message: message.into(),
            detail,
        });
        while self.toasts.len() > MAX_TOASTS {
            self.toasts.pop_front();
        }
        cx.notify();
    }

    /// Removes the toast with `id` from the queue.
    pub fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        self.toasts.retain(|t| t.id != id);
        cx.notify();
    }

    /// Collapses or expands the left sidebar and persists preferences when enabled.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.prefs.left_sidebar_open = !self.prefs.left_sidebar_open;
        self.save_prefs_if_enabled();
        cx.notify();
    }

    /// Collapses or expands the right inspector drawer and persists preferences when enabled.
    pub fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        self.prefs.right_inspector_open = !self.prefs.right_inspector_open;
        self.save_prefs_if_enabled();
        cx.notify();
    }

    /// Switches the center workspace view.
    pub fn set_active_view(&mut self, view: ActiveView, cx: &mut Context<Self>) {
        let prev = self.active_view;
        self.active_view = view;
        if view == ActiveView::NeedsReview {
            self.grid.status_filter = StatusFilter::NeedsReview;
            if let Some(snap) = self.snapshot.clone() {
                self.grid.recompute(&snap);
            }
        } else if prev == ActiveView::NeedsReview && view == ActiveView::CatalogGrid {
            self.grid.status_filter = StatusFilter::All;
            if let Some(snap) = self.snapshot.clone() {
                self.grid.recompute(&snap);
            }
        }
        if view != ActiveView::CatalogGrid && view != ActiveView::NeedsReview {
            self.grid.search_focused = false;
        }
        if view != ActiveView::HelpGuide {
            self.help_state.search_focused = false;
        }
        if view != ActiveView::SpeciesTally {
            self.species_tally.query_focused = false;
        }
        if view != ActiveView::Locations {
            self.locations.input_focused = false;
            self.locations.active_subdir_input = None;
        }
        cx.notify();
    }

    /// Jumps from `Species Tally` into `Catalog Grid` filtered to `species`.
    pub fn jump_to_species_in_grid(&mut self, species: &str, cx: &mut Context<Self>) {
        self.grid.status_filter = StatusFilter::All;
        self.grid.category_filter = None;
        self.grid.subdirectory_filter = None;
        self.grid.search_query = species.to_string();
        if let Some(snap) = self.snapshot.clone() {
            self.grid.recompute(&snap);
        }
        self.set_active_view(ActiveView::CatalogGrid, cx);
    }

    /// Loads a non-mutating reclassification preview into `Review Diff` off the UI thread.
    pub fn load_review_diff_preview(&mut self, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        if self.review_diff.is_loading {
            return;
        }
        self.review_diff.is_loading = true;
        self.review_diff.error = None;
        self.review_diff.selected_to_apply.clear();
        let req_gen = self.archive_load_gen;
        let req_version = self.review_diff_version;
        cx.notify();

        let manifest_path = snap.manifest_path.clone();
        let archive_root = snap.archive_root.clone();
        let mode = snap.mode;
        let task = cx.background_executor().spawn(async move {
            let db = ManifestDb::open(&manifest_path).map_err(|e| e.to_string())?;
            let cfg = OrganizeConfig {
                input: archive_root.clone(),
                dry_run: true,
                reclassify: true,
                no_prompt: true,
                update_region_cache: false,
                mode,
                ..OrganizeConfig::default()
            };
            preview_reclassify(&db, &archive_root, &cfg).map_err(|e| e.to_string())
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |app, cx| {
                if app.archive_load_gen != req_gen {
                    return;
                }
                app.review_diff.is_loading = false;
                let version_changed = app.review_diff_version != req_version;
                match res {
                    Ok(rows) => {
                        app.review_diff.rows = rows;
                        app.review_diff.error = None;
                        app.review_diff.stale = version_changed;
                        if version_changed {
                            app.review_diff.selected_to_apply.clear();
                        }
                    }
                    Err(err) => {
                        app.review_diff.error = Some(err.clone());
                        app.push_toast(
                            ToastLevel::Error,
                            "Reclassify preview failed",
                            Some(err),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Applies only the rows explicitly toggled to `Take` in `Review Diff`.
    pub fn apply_review_diff_selected(&mut self, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let rows: Vec<ReclassifyDiffRow> = self
            .review_diff
            .selected_rows()
            .into_iter()
            .cloned()
            .collect();
        if rows.is_empty() || self.review_diff.is_applying {
            return;
        }
        self.review_diff.is_applying = true;
        self.review_diff.error = None;
        self.bump_review_diff_version();
        let req_gen = self.archive_load_gen;
        cx.notify();

        let (reply_tx, reply_rx) = mpsc::channel();
        let _ = self.db_writer.send(DbWriteJob::ApplyDiffBatch {
            manifest_path: snap.manifest_path.clone(),
            operating_root: snap.archive_root.clone(),
            mode: snap.mode,
            rows: rows.clone(),
            reply: reply_tx,
        });

        let wait_task = cx
            .background_executor()
            .spawn(async move { reply_rx.recv().map_err(|_| "DB writer stopped".to_string()) });
        cx.spawn(async move |this, cx| {
            let recv_res = wait_task.await;
            let _ = this.update(cx, |app, cx| {
                let result = match recv_res {
                    Ok(result) => result,
                    Err(err) => DiffApplyOutcome {
                        error: Some(err),
                        ..DiffApplyOutcome::default()
                    },
                };
                if app.archive_load_gen != req_gen {
                    app.absorb_dirty_and_reschedule(cx);
                    return;
                }
                let DiffApplyOutcome {
                    outcomes,
                    skipped,
                    error: maybe_err,
                } = result;
                app.review_diff.is_applying = false;
                let mut applied_ids = std::collections::HashSet::new();
                if !outcomes.is_empty() {
                    let mut undo_edits = Vec::new();
                    for outcome in outcomes {
                        for (decision, _) in &outcome.updated {
                            applied_ids.insert(decision.bundle_id.clone());
                        }
                        app.apply_updated_pairs(&outcome.updated);
                        undo_edits.extend(outcome.undo_entries);
                    }
                    if !undo_edits.is_empty() {
                        app.undo_stack.push(UndoBatch::from_edits(undo_edits));
                    }
                    for row in &mut app.review_diff.rows {
                        if applied_ids.contains(&row.bundle_id) {
                            row.current_category = row.proposed_category.clone();
                            row.current_species_slug = row.proposed_species_slug.clone();
                            row.current_tier = row.proposed_tier;
                            row.current_confidence = row.proposed_confidence;
                            row.is_human_reviewed = true;
                            row.changed = false;
                        }
                    }
                    app.review_diff
                        .selected_to_apply
                        .retain(|id| !applied_ids.contains(id));
                }
                if !skipped.is_empty() {
                    let skipped_ids: std::collections::HashSet<String> =
                        skipped.iter().map(|skip| skip.bundle_id.clone()).collect();
                    app.review_diff
                        .selected_to_apply
                        .retain(|id| !skipped_ids.contains(id));
                    app.review_diff.stale = true;
                    let detail = skipped
                        .iter()
                        .map(|skip| format!("{}: {}", skip.bundle_id, skip.reason))
                        .collect::<Vec<_>>()
                        .join("; ");
                    let skip_message =
                        format!("Skipped {} row(s) since preview: {detail}", skipped.len());
                    app.review_diff.error = Some(skip_message.clone());
                    app.push_toast(
                        ToastLevel::Warning,
                        "Skipped stale review diff row(s)",
                        Some(skip_message),
                        cx,
                    );
                }
                app.absorb_dirty_and_reschedule(cx);
                if !applied_ids.is_empty() && maybe_err.is_none() && skipped.is_empty() {
                    app.push_toast(
                        ToastLevel::Success,
                        format!("Applied {} reclassification change(s)", applied_ids.len()),
                        None,
                        cx,
                    );
                }
                if let Some(err) = maybe_err {
                    app.review_diff.error = Some(err.clone());
                    app.push_toast(
                        ToastLevel::Error,
                        "Failed to apply diff changes",
                        Some(err),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Resolves and applies a location override for the current scope in the `Locations` view.
    pub fn apply_location_from_current_scope(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        match self.locations.target_scope {
            LocationTargetScope::WholeTrip => {
                let trip_keys = whole_trip_target_keys(&snap);
                if trip_keys.is_empty() {
                    self.locations.error =
                        Some("No trip folders found in this archive.".to_string());
                    cx.notify();
                    return;
                }
                if trip_keys.len() == 1 {
                    self.apply_location_override(trip_keys[0].clone(), None, query, cx);
                } else {
                    self.apply_location_override_directories(trip_keys, query, cx);
                }
            }
            LocationTargetScope::SelectedBundle => {
                let Some(row) = self.grid.active_row(&snap) else {
                    self.locations.error = Some("No active photo selected.".to_string());
                    cx.notify();
                    return;
                };
                self.apply_location_override(
                    row.trip_folder_name.clone(),
                    Some(row.bundle_id.clone()),
                    query,
                    cx,
                );
            }
            LocationTargetScope::SelectedMultiple => {
                let targets: Vec<(String, String)> = snap
                    .rows
                    .iter()
                    .filter(|r| self.grid.selected_bundle_ids.contains(&r.bundle_id))
                    .map(|r| (r.trip_folder_name.clone(), r.bundle_id.clone()))
                    .collect();
                if targets.is_empty() {
                    self.locations.error = Some("No photos selected.".to_string());
                    cx.notify();
                    return;
                }
                self.apply_location_override_batch(targets, query, cx);
            }
        }
    }

    /// Resolves `query` once and applies a batch of `(directory_key, bundle_id)` overrides
    /// sequentially inside a single background DB job, emitting a single summary toast.
    pub fn apply_location_override_batch(
        &mut self,
        targets: Vec<(String, String)>,
        query: String,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let trimmed = query.trim().to_string();
        if trimmed.is_empty() {
            self.locations.error =
                Some("Enter a place name, coordinates, DMS, or Google Maps URL.".to_string());
            cx.notify();
            return;
        }
        if targets.is_empty() {
            self.locations.error = Some("No photos selected.".to_string());
            cx.notify();
            return;
        }
        self.bump_review_diff_version();
        self.locations.is_applying = true;
        self.locations.error = None;
        self.locations.status_message = None;
        cx.notify();

        let cached_gaz = self.gazetteer.clone();
        let resolve_task = cx.background_executor().spawn(async move {
            let gaz = match cached_gaz {
                Some(g) => g,
                None => Arc::new(GazetteerEngine::load_embedded().map_err(|e| e.to_string())?),
            };
            let resolved = resolve_from_override(&trimmed, &gaz)
                .ok_or_else(|| format!("Could not resolve location '{trimmed}'."))?;
            Ok::<_, String>((gaz, resolved))
        });

        let manifest_path = snap.manifest_path.clone();
        let db_tx = self.db_writer.clone();
        let req_gen = self.archive_load_gen;

        cx.spawn(async move |this, cx| {
            let (gaz, resolved) = match resolve_task.await {
                Ok(pair) => pair,
                Err(err) => {
                    let _ = this.update(cx, |app, cx| {
                        if app.archive_load_gen != req_gen {
                            return;
                        }
                        app.locations.is_applying = false;
                        app.locations.error = Some(err.clone());
                        app.push_toast(
                            ToastLevel::Error,
                            "Location resolution failed",
                            Some(err),
                            cx,
                        );
                        cx.notify();
                    });
                    return;
                }
            };

            let batch_targets = targets.clone();
            let (reply_tx, reply_rx) = mpsc::channel();
            let _ = db_tx.send(DbWriteJob::SetLocationBatch {
                manifest_path,
                targets: batch_targets,
                resolved: resolved.clone(),
                reply: reply_tx,
            });

            let write_recv = cx
                .background_executor()
                .spawn(async move { reply_rx.recv().map_err(|_| "DB writer stopped".to_string()) })
                .await;

            let _ = this.update(cx, |app, cx| {
                let (outcomes, maybe_err) = match write_recv {
                    Ok(pair) => pair,
                    Err(err) => (Vec::new(), Some(err)),
                };
                if app.archive_load_gen != req_gen {
                    app.absorb_dirty_and_reschedule(cx);
                    return;
                }
                app.gazetteer = Some(gaz);
                app.locations.is_applying = false;
                if !outcomes.is_empty() {
                    let bundle_ids: Vec<String> =
                        outcomes.iter().map(|(bid, _)| bid.clone()).collect();
                    let captured = app.capture_location_undo_for_bundles(&bundle_ids);
                    let count = outcomes.len();
                    let mut locations = Vec::new();
                    for (bid, outcome) in outcomes {
                        locations.extend(outcome.location_undo);
                        app.apply_bundle_locations_to_snapshot(
                            std::slice::from_ref(&bid),
                            &resolved,
                        );
                    }
                    let summary = format!(
                        "Updated location to '{}' for {count} photo(s)",
                        resolved.name
                    );
                    app.locations.resolved_preview = Some(resolved.clone());
                    app.locations.status_message = Some(summary.clone());
                    if !locations.is_empty() {
                        app.undo_stack.push(captured.with_locations(locations));
                    }
                    app.invalidate_review_diff();
                    app.absorb_dirty_and_reschedule(cx);
                    if maybe_err.is_none() {
                        app.locations.error = None;
                        app.push_toast(ToastLevel::Success, summary, None, cx);
                    }
                } else {
                    app.absorb_dirty_and_reschedule(cx);
                }
                if let Some(err) = maybe_err {
                    app.locations.error = Some(err.clone());
                    app.push_toast(ToastLevel::Error, "Failed to save locations", Some(err), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Resolves `query` once and applies directory overrides for each trip-scope key in one job.
    pub fn apply_location_override_directories(
        &mut self,
        directory_keys: Vec<String>,
        query: String,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let trimmed = query.trim().to_string();
        if trimmed.is_empty() {
            self.locations.error =
                Some("Enter a place name, coordinates, DMS, or Google Maps URL.".to_string());
            cx.notify();
            return;
        }
        if directory_keys.is_empty() {
            self.locations.error = Some("No trip folders found in this archive.".to_string());
            cx.notify();
            return;
        }
        self.bump_review_diff_version();
        self.locations.is_applying = true;
        self.locations.error = None;
        self.locations.status_message = None;
        cx.notify();

        let cached_gaz = self.gazetteer.clone();
        let resolve_task = cx.background_executor().spawn(async move {
            let gaz = match cached_gaz {
                Some(g) => g,
                None => Arc::new(GazetteerEngine::load_embedded().map_err(|e| e.to_string())?),
            };
            let resolved = resolve_from_override(&trimmed, &gaz)
                .ok_or_else(|| format!("Could not resolve location '{trimmed}'."))?;
            Ok::<_, String>((gaz, resolved))
        });

        let manifest_path = snap.manifest_path.clone();
        let db_tx = self.db_writer.clone();
        let req_gen = self.archive_load_gen;

        cx.spawn(async move |this, cx| {
            let (gaz, resolved) = match resolve_task.await {
                Ok(pair) => pair,
                Err(err) => {
                    let _ = this.update(cx, |app, cx| {
                        if app.archive_load_gen != req_gen {
                            return;
                        }
                        app.locations.is_applying = false;
                        app.locations.error = Some(err.clone());
                        app.push_toast(
                            ToastLevel::Error,
                            "Location resolution failed",
                            Some(err),
                            cx,
                        );
                        cx.notify();
                    });
                    return;
                }
            };

            let batch_keys = directory_keys.clone();
            let (reply_tx, reply_rx) = mpsc::channel();
            let _ = db_tx.send(DbWriteJob::SetDirectoryBatch {
                manifest_path,
                directory_keys: batch_keys,
                resolved: resolved.clone(),
                reply: reply_tx,
            });

            let write_recv = cx
                .background_executor()
                .spawn(async move { reply_rx.recv().map_err(|_| "DB writer stopped".to_string()) })
                .await;

            let _ = this.update(cx, |app, cx| {
                let (outcomes, maybe_err) = match write_recv {
                    Ok(pair) => pair,
                    Err(err) => (Vec::new(), Some(err)),
                };
                if app.archive_load_gen != req_gen {
                    app.absorb_dirty_and_reschedule(cx);
                    return;
                }
                app.gazetteer = Some(gaz);
                app.locations.is_applying = false;
                if !outcomes.is_empty() {
                    let keys: Vec<String> = outcomes.iter().map(|(key, _)| key.clone()).collect();
                    let captured = app.capture_location_undo_for_directories(&keys);
                    let count = outcomes.len();
                    let mut locations = Vec::new();
                    for (key, outcome) in outcomes {
                        locations.extend(outcome.location_undo);
                        app.apply_directory_locations_to_snapshot(std::slice::from_ref(&(
                            key,
                            resolved.clone(),
                        )));
                    }
                    let summary = format!(
                        "Updated location to '{}' for {count} trip folder(s)",
                        resolved.name
                    );
                    app.locations.resolved_preview = Some(resolved.clone());
                    app.locations.status_message = Some(summary.clone());
                    if !locations.is_empty() {
                        app.undo_stack.push(captured.with_locations(locations));
                    }
                    app.invalidate_review_diff();
                    app.absorb_dirty_and_reschedule(cx);
                    if maybe_err.is_none() {
                        app.locations.error = None;
                        app.push_toast(ToastLevel::Success, summary, None, cx);
                    }
                } else {
                    app.absorb_dirty_and_reschedule(cx);
                }
                if let Some(err) = maybe_err {
                    app.locations.error = Some(err.clone());
                    app.push_toast(ToastLevel::Error, "Failed to save locations", Some(err), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Resolves `query` via the embedded gazetteer/coordinate parser and writes through
    /// via `apply_location_ext` on the serialized DB worker.
    pub fn apply_location_override(
        &mut self,
        directory_key: String,
        file_target: Option<String>,
        query: String,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let trimmed = query.trim().to_string();
        if trimmed.is_empty() {
            self.locations.error =
                Some("Enter a place name, coordinates, DMS, or Google Maps URL.".to_string());
            cx.notify();
            return;
        }
        if file_target.is_none() && directory_key.trim().is_empty() {
            self.locations.error =
                Some("No trip folder selected for location override.".to_string());
            cx.notify();
            return;
        }
        self.bump_review_diff_version();
        self.locations.is_applying = true;
        self.locations.error = None;
        self.locations.status_message = None;
        cx.notify();

        let cached_gaz = self.gazetteer.clone();
        let resolve_task = cx.background_executor().spawn(async move {
            let gaz = match cached_gaz {
                Some(g) => g,
                None => Arc::new(GazetteerEngine::load_embedded().map_err(|e| e.to_string())?),
            };
            let resolved = resolve_from_override(&trimmed, &gaz)
                .ok_or_else(|| format!("Could not resolve location '{trimmed}'."))?;
            Ok::<_, String>((gaz, resolved))
        });

        let manifest_path = snap.manifest_path.clone();
        let db_tx = self.db_writer.clone();
        let req_gen = self.archive_load_gen;

        cx.spawn(async move |this, cx| {
            let (gaz, resolved) = match resolve_task.await {
                Ok(pair) => pair,
                Err(err) => {
                    let _ = this.update(cx, |app, cx| {
                        if app.archive_load_gen != req_gen {
                            return;
                        }
                        app.locations.is_applying = false;
                        app.locations.error = Some(err.clone());
                        app.push_toast(
                            ToastLevel::Error,
                            "Location resolution failed",
                            Some(err),
                            cx,
                        );
                        cx.notify();
                    });
                    return;
                }
            };

            let (reply_tx, reply_rx) = mpsc::channel();
            let _ = db_tx.send(DbWriteJob::SetLocation {
                manifest_path,
                directory_key: directory_key.clone(),
                file_target: file_target.clone(),
                resolved: resolved.clone(),
                reply: reply_tx,
            });

            let write_res = cx
                .background_executor()
                .spawn(async move { reply_rx.recv().map_err(|_| "DB writer stopped".to_string()) })
                .await
                .and_then(|inner| inner);

            let _ = this.update(cx, |app, cx| {
                if app.archive_load_gen != req_gen {
                    app.absorb_dirty_and_reschedule(cx);
                    return;
                }
                app.gazetteer = Some(gaz);
                app.locations.is_applying = false;
                match write_res {
                    Ok(outcome) => {
                        let captured = if let Some(ref bid) = file_target {
                            app.capture_location_undo_for_bundles(std::slice::from_ref(bid))
                        } else {
                            app.capture_location_undo_for_directories(std::slice::from_ref(
                                &directory_key,
                            ))
                        };
                        app.locations.resolved_preview = Some(resolved.clone());
                        app.locations.status_message = Some(outcome.summary.clone());
                        app.locations.error = None;
                        if let Some(ref bid) = file_target {
                            app.apply_bundle_locations_to_snapshot(
                                std::slice::from_ref(bid),
                                &resolved,
                            );
                        } else {
                            app.apply_directory_locations_to_snapshot(std::slice::from_ref(&(
                                directory_key.clone(),
                                resolved.clone(),
                            )));
                        }
                        let locations: Vec<LocationUndoEntry> =
                            outcome.location_undo.into_iter().collect();
                        if !locations.is_empty() {
                            app.undo_stack.push(captured.with_locations(locations));
                        }
                        app.invalidate_review_diff();
                        app.absorb_dirty_and_reschedule(cx);
                        app.push_toast(ToastLevel::Success, outcome.summary, None, cx);
                    }
                    Err(err) => {
                        app.absorb_dirty_and_reschedule(cx);
                        app.locations.error = Some(err.clone());
                        app.push_toast(ToastLevel::Error, "Failed to save location", Some(err), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts hydrating evicted files for `bundle_ids` (or all evicted files when `None`).
    pub fn start_hydrate_evicted(
        &mut self,
        bundle_ids: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = self.snapshot.as_ref() else {
            return;
        };
        let paths = self.evicted.paths_for(snap, bundle_ids.as_deref());
        if paths.is_empty() {
            return;
        }
        self.start_hydrate_paths(paths, false, cx);
    }

    /// Hydrates explicit `paths` via [`hydrate_dataless_files`] with live progress bar and cancel.
    ///
    /// When `pre_cancel` is `true`, the created [`CancelToken`] is signalled immediately so
    /// callers/tests can deterministically verify cooperative cancellation.
    pub fn start_hydrate_paths(
        &mut self,
        paths: Vec<PathBuf>,
        pre_cancel: bool,
        cx: &mut Context<Self>,
    ) {
        let total = paths.len();
        if total == 0 || self.evicted.is_hydrating {
            return;
        }
        let cancel = CancelToken::default();
        if pre_cancel {
            cancel.cancel();
        }
        self.evicted.is_hydrating = true;
        self.evicted.error = None;
        let req_gen = self.archive_load_gen;
        self.active_job = Some(ActiveJob {
            label: "Hydrate Files".to_string(),
            stage: "hydrate".to_string(),
            current: 0,
            total: Some(total),
            message: format!("0 / {total} files"),
            cancel: cancel.clone(),
        });
        cx.notify();

        let evicted_probes: Vec<(String, PathBuf)> = self
            .snapshot
            .as_ref()
            .map(|snap| {
                snap.rows
                    .iter()
                    .filter(|r| r.is_evicted)
                    .map(|r| (r.bundle_id.clone(), r.active_primary_path().to_path_buf()))
                    .collect()
            })
            .unwrap_or_default();

        let (prog_tx, prog_rx) = mpsc::channel::<ProgressEvent>();
        let (done_tx, done_rx) = mpsc::channel::<
            std::result::Result<(HydrationStats, Vec<(String, bool, bool)>), String>,
        >();
        let sink: ProgressSink = Arc::new(move |event: &ProgressEvent| {
            let _ = prog_tx.send(event.clone());
        });
        let bg_cancel = cancel;
        let _ = thread::Builder::new()
            .name("avicull-hydrate".to_string())
            .spawn(move || {
                let res = hydrate_dataless_files(&paths, Some(&sink), Some(&bg_cancel))
                    .map(|stats| {
                        let refreshed = evicted_probes
                            .into_iter()
                            .map(|(bid, p)| {
                                let evicted = avicull::types::is_dataless_file(&p);
                                let is_local = !evicted && p.exists();
                                (bid, is_local, evicted)
                            })
                            .collect();
                        (stats, refreshed)
                    })
                    .map_err(|e| e.to_string());
                let _ = done_tx.send(res);
            });

        cx.spawn(async move |this, cx| loop {
            while let Ok(ev) = prog_rx.try_recv() {
                let _ = this.update(cx, |app, cx| {
                    if app.archive_load_gen != req_gen {
                        return;
                    }
                    if let Some(job) = &mut app.active_job {
                        job.stage = ev.stage;
                        job.current = ev.current;
                        job.total = ev.total;
                        job.message = ev.message;
                    }
                    cx.notify();
                });
            }
            match done_rx.try_recv() {
                Ok(done_res) => {
                    let _ = this.update(cx, |app, cx| {
                        if app.archive_load_gen != req_gen {
                            return;
                        }
                        app.evicted.is_hydrating = false;
                        app.active_job = None;
                        match done_res {
                            Ok((stats, refreshed)) => {
                                let msg = if stats.cancelled {
                                    format!("Hydration cancelled ({} done)", stats.hydrated)
                                } else {
                                    format!(
                                        "Hydrated {} file(s) ({} skipped, {} failed)",
                                        stats.hydrated, stats.skipped, stats.failed
                                    )
                                };
                                let level = if stats.cancelled {
                                    ToastLevel::Warning
                                } else if stats.failed > 0 {
                                    ToastLevel::Error
                                } else {
                                    ToastLevel::Success
                                };
                                app.evicted.last_stats = Some(stats);
                                if !refreshed.is_empty() {
                                    let any_materialized = refreshed
                                        .iter()
                                        .any(|(_, is_local, is_evicted)| *is_local && !*is_evicted);
                                    if any_materialized {
                                        app.grid_cache.clear_negative_cache();
                                        app.loupe_cache.clear_negative_cache();
                                    }
                                    if let Some(arc_snap) = app.snapshot.as_mut() {
                                        let snap = Arc::make_mut(arc_snap);
                                        for (bid, is_local, is_evicted) in refreshed {
                                            if !is_evicted {
                                                app.evicted.selected_bundle_ids.remove(&bid);
                                            }
                                            if let Some(row) =
                                                snap.rows.iter_mut().find(|r| r.bundle_id == bid)
                                            {
                                                row.is_local = is_local;
                                                row.is_evicted = is_evicted;
                                            }
                                        }
                                    }
                                }
                                app.push_toast(level, msg, None, cx);
                            }
                            Err(err) => {
                                app.evicted.error = Some(err.clone());
                                app.push_toast(
                                    ToastLevel::Error,
                                    "Hydration failed",
                                    Some(err),
                                    cx,
                                );
                            }
                        }
                        cx.notify();
                    });
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    let _ = this.update(cx, |app, cx| {
                        if app.archive_load_gen != req_gen {
                            return;
                        }
                        app.evicted.is_hydrating = false;
                        app.active_job = None;
                        let err = "Hydration worker exited unexpectedly".to_string();
                        app.evicted.error = Some(err.clone());
                        app.push_toast(ToastLevel::Error, "Hydration failed", Some(err), cx);
                        cx.notify();
                    });
                    break;
                }
            }
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
        })
        .detach();
    }

    /// Opens the action sheet for `id`, routing [`CommandId::Help`] to the Help Guide once no
    /// action job is running.
    ///
    /// While an action sheet worker is running, every target (including `Help`) is refused so a
    /// live worker remains tracked and cancellable; use the sheet's Cancel button or close it
    /// first.
    pub fn open_action_sheet(&mut self, id: CommandId, cx: &mut Context<Self>) {
        if self.action_sheet.as_ref().is_some_and(|s| s.running) {
            self.push_toast(
                ToastLevel::Warning,
                "Cancel the active job before opening another action sheet",
                None,
                cx,
            );
            return;
        }
        if id == CommandId::Help {
            self.active_action_sheet = None;
            self.action_sheet = None;
            self.set_active_view(ActiveView::HelpGuide, cx);
            return;
        }
        let Some(desc) = self.commands.iter().find(|d| d.id == id).cloned() else {
            return;
        };
        let state = ActionSheetState::new(
            &desc,
            self.active_archive.as_deref(),
            self.snapshot.as_deref(),
        );
        self.inspector.blur_species_input();
        self.grid.search_focused = false;
        self.help_state.search_focused = false;
        self.species_tally.query_focused = false;
        self.locations.input_focused = false;
        self.locations.active_subdir_input = None;
        self.active_action_sheet = Some(id);
        self.action_sheet = Some(state);

        if id == CommandId::Models {
            self.refresh_models_status(cx);
        }
        cx.notify();
    }

    /// Closes any open action sheet modal, cancelling any cancellable running worker and
    /// invalidating its completion so stale updates never touch a later sheet or archive.
    ///
    /// Refuses while a non-cancellable worker is still running so it remains tracked.
    pub fn close_action_sheet(&mut self, cx: &mut Context<Self>) {
        if self
            .action_sheet
            .as_ref()
            .is_some_and(|sheet| sheet.running && sheet.cancel.is_none())
        {
            self.push_toast(
                ToastLevel::Warning,
                "Cannot close this sheet while a non-cancellable job is still running",
                None,
                cx,
            );
            return;
        }
        if self.action_sheet.as_ref().is_some_and(|s| s.running) {
            self.invalidate_action_sheet_job(
                "Closed sheet; cancelled running job",
                "Closed sheet while job is still running",
            );
        }
        self.active_action_sheet = None;
        self.action_sheet = None;
        cx.notify();
    }

    /// Refreshes the native model-cache status readout off the UI thread.
    pub fn refresh_models_status(&mut self, cx: &mut Context<Self>) {
        let cache_dir = self
            .action_sheet
            .as_ref()
            .and_then(|s| s.values.get("cache_dir"))
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".cache/avicull/models"))
            })
            .unwrap_or_else(|| PathBuf::from("models"));
        let task = cx
            .background_executor()
            .spawn(async move { render_models_status(&cache_dir) });
        cx.spawn(async move |this, cx| {
            let status = task.await;
            let _ = this.update(cx, |app, cx| {
                if let Some(sheet) = app.action_sheet.as_mut() {
                    if sheet.command_id == CommandId::Models {
                        sheet.models_status = Some(status);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Executes the active descriptor-driven action sheet on a background thread with live progress.
    ///
    /// - For [`CommandId::Clean`], the first invocation arms explicit confirmation naming `run_id`
    ///   and operation count before any rollback runs.
    /// - For [`CommandId::Update`], runs check-only [`check_latest_release_readonly`] (`#116`)
    ///   and never calls `perform_self_update(false)`.
    pub fn run_active_action_sheet(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = self.action_sheet.as_mut() else {
            return;
        };
        if sheet.running {
            return;
        }
        let cmd_id = sheet.command_id;

        if cmd_id == CommandId::Clean && !sheet.clean_confirm_pending {
            sheet.clean_confirm_pending = true;
            cx.notify();
            return;
        }

        if cmd_id == CommandId::Models
            && sheet.values.get("action").map_or("status", String::as_str) != "update"
        {
            self.refresh_models_status(cx);
            return;
        }

        let values = sheet.values.clone();
        let cancellable = sheet.cancellable;
        let cancel = CancelToken::new();
        self.action_job_gen = self.action_job_gen.wrapping_add(1);
        let job_gen = self.action_job_gen;
        sheet.running = true;
        sheet.clean_confirm_pending = false;
        sheet.last_result = None;
        sheet.progress = None;
        sheet.cancel = cancellable.then(|| cancel.clone());
        sheet.push_log(format!("Starting: {}", sheet.cli_preview));
        let target_archive = values
            .get("input")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| self.active_archive.clone());

        if cmd_id == CommandId::Update {
            let (tx, rx) =
                mpsc::channel::<std::result::Result<avicull::update::UpdateCheckResult, String>>();
            let (done_tx, done_rx) = mpsc::channel::<()>();
            self.track_action_worker_done(done_rx);
            let worker_cancel = cancel.clone();
            std::thread::spawn(move || {
                let res = if worker_cancel.is_cancelled() {
                    Err("Update cancelled".to_string())
                } else {
                    let check = check_latest_release_readonly(avicull::APP_VERSION)
                        .map_err(|e| e.to_string());
                    if worker_cancel.is_cancelled() {
                        Err("Update cancelled".to_string())
                    } else {
                        check
                    }
                };
                let _ = done_tx.send(());
                let _ = tx.send(res);
            });
            cx.notify();
            cx.spawn(async move |this, cx| loop {
                match rx.try_recv() {
                    Ok(res) => {
                        let _ = this.update(cx, |app, cx| {
                            if app.action_job_gen != job_gen {
                                return;
                            }
                            app.action_worker_done = None;
                            if let Some(s) = app.action_sheet.as_mut() {
                                if s.command_id == CommandId::Update {
                                    s.running = false;
                                    s.cancel = None;
                                    match res {
                                        Ok(check) => {
                                            let msg = if check.update_available {
                                                format!(
                                                    "Update available: {} (current {}) — check-only (#116)",
                                                    check.latest_version, check.current_version
                                                )
                                            } else {
                                                format!(
                                                    "Up to date: {} (latest {}) — check-only (#116)",
                                                    check.current_version, check.latest_version
                                                )
                                            };
                                            s.push_log(msg.clone());
                                            s.last_result = Some(Ok(msg));
                                            s.update_check = Some(check);
                                        }
                                        Err(err) => {
                                            s.push_log(format!("Update check failed: {err}"));
                                            s.last_result = Some(Err(err));
                                        }
                                    }
                                    cx.notify();
                                }
                            }
                        });
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => {
                        let _ = this.update(cx, |app, cx| {
                            if app.action_job_gen != job_gen {
                                return;
                            }
                            app.action_worker_done = None;
                            if let Some(s) = app.action_sheet.as_mut() {
                                if s.command_id == CommandId::Update {
                                    s.running = false;
                                    s.cancel = None;
                                    let err = "Update check worker exited unexpectedly".to_string();
                                    s.push_log(format!("Update check failed: {err}"));
                                    s.last_result = Some(Err(err));
                                    cx.notify();
                                }
                            }
                        });
                        break;
                    }
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            })
            .detach();
            return;
        }

        if cmd_id == CommandId::Report {
            let format = values
                .get("format")
                .cloned()
                .unwrap_or_else(|| "json".to_string());
            let run_id_opt = values.get("run_id").cloned().filter(|s| !s.is_empty());
            let db_path = values
                .get("db")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    resolve_manifest_db_path(None, None, target_archive.as_deref(), None)
                });
            let (tx, rx) = mpsc::channel::<
                std::result::Result<(Vec<ReportTableRow>, String, usize), String>,
            >();
            let (done_tx, done_rx) = mpsc::channel::<()>();
            self.track_action_worker_done(done_rx);
            let worker_cancel = cancel.clone();
            std::thread::spawn(move || {
                let outcome = (|| -> anyhow::Result<(Vec<ReportTableRow>, String, usize)> {
                    if worker_cancel.is_cancelled() {
                        anyhow::bail!("Report cancelled");
                    }
                    let db = ManifestDb::open(&db_path)?;
                    let resolved_run = match run_id_opt {
                        Some(id) => Some(id),
                        None => db.get_latest_run_id()?,
                    };
                    if worker_cancel.is_cancelled() {
                        anyhow::bail!("Report cancelled");
                    }
                    let cached = db.get_all_bundles(resolved_run.as_deref())?;
                    if worker_cancel.is_cancelled() {
                        anyhow::bail!("Report cancelled");
                    }
                    let raw = render_report(&cached, &format)?;
                    let mut stats: std::collections::BTreeMap<String, (usize, f32)> =
                        std::collections::BTreeMap::new();
                    for (dec, _) in &cached {
                        let entry = stats
                            .entry(dec.assigned_species_slug().to_string())
                            .or_insert((0, 0.0));
                        entry.0 += 1;
                        entry.1 += dec.final_confidence;
                    }
                    let mut rows: Vec<ReportTableRow> = stats
                        .into_iter()
                        .map(|(species, (count, total_conf))| ReportTableRow {
                            species,
                            count,
                            mean_confidence: if count > 0 {
                                total_conf / count as f32
                            } else {
                                0.0
                            },
                        })
                        .collect();
                    crate::action_sheet::sort_report_rows(
                        &mut rows,
                        crate::action_sheet::ReportSortColumn::Count,
                        false,
                    );
                    if worker_cancel.is_cancelled() {
                        anyhow::bail!("Report cancelled");
                    }
                    Ok((rows, raw, cached.len()))
                })()
                .map_err(|e| e.to_string());
                let _ = done_tx.send(());
                let _ = tx.send(outcome);
            });
            cx.notify();
            cx.spawn(async move |this, cx| loop {
                match rx.try_recv() {
                    Ok(res) => {
                        let _ = this.update(cx, |app, cx| {
                            if app.action_job_gen != job_gen {
                                return;
                            }
                            app.action_worker_done = None;
                            if let Some(s) = app.action_sheet.as_mut() {
                                if s.command_id == CommandId::Report {
                                    s.running = false;
                                    s.cancel = None;
                                    match res {
                                        Ok((rows, raw, total)) => {
                                            let msg = format!(
                                                "Report ready: {} species across {total} bundles",
                                                rows.len()
                                            );
                                            s.report_rows = rows;
                                            s.report_raw_preview = Some(Arc::new(raw));
                                            s.push_log(msg.clone());
                                            s.last_result = Some(Ok(msg));
                                        }
                                        Err(err) => {
                                            s.push_log(format!("Report failed: {err}"));
                                            s.last_result = Some(Err(err));
                                        }
                                    }
                                    cx.notify();
                                }
                            }
                        });
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => {
                        let _ = this.update(cx, |app, cx| {
                            if app.action_job_gen != job_gen {
                                return;
                            }
                            app.action_worker_done = None;
                            if let Some(s) = app.action_sheet.as_mut() {
                                if s.command_id == CommandId::Report {
                                    s.running = false;
                                    s.cancel = None;
                                    let err = "Report worker exited unexpectedly".to_string();
                                    s.push_log(format!("Report failed: {err}"));
                                    s.last_result = Some(Err(err));
                                    cx.notify();
                                }
                            }
                        });
                        break;
                    }
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            })
            .detach();
            return;
        }

        let should_reload = should_reload_after_command(cmd_id, &values);
        let cmd = match build_cli_command(cmd_id, &values) {
            Ok(c) => c,
            Err(err) => {
                let msg = err.to_string();
                if let Some(sheet) = self.action_sheet.as_mut() {
                    sheet.running = false;
                    sheet.cancel = None;
                    sheet.progress = None;
                    sheet.push_log(format!("Validation error: {msg}"));
                    sheet.last_result = Some(Err(msg));
                }
                cx.notify();
                return;
            }
        };

        enum ActionMsg {
            Progress(ProgressEvent),
            Done(std::result::Result<(), String>),
        }

        let (tx, rx) = mpsc::channel::<ActionMsg>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        self.track_action_worker_done(done_rx);
        let tx_prog = tx.clone();
        let bg_cancel = cancellable.then(|| cancel.clone());
        std::thread::spawn(move || {
            let sink: ProgressSink = Arc::new(move |ev: &ProgressEvent| {
                let _ = tx_prog.send(ActionMsg::Progress(ev.clone()));
            });
            let result = run_command_with_progress(cmd, Some(&sink), bg_cancel.as_ref())
                .map_err(|e| e.to_string());
            let _ = done_tx.send(());
            let _ = tx.send(ActionMsg::Done(result));
        });

        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut finished = false;
            while !finished {
                let mut batch = Vec::new();
                let mut disconnected = false;
                loop {
                    match rx.try_recv() {
                        Ok(msg) => batch.push(msg),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if !batch.is_empty() {
                    let _ = this.update(cx, |app, cx| {
                        if app.action_job_gen != job_gen {
                            finished = true;
                            return;
                        }
                        for msg in batch {
                            match msg {
                                ActionMsg::Progress(ev) => {
                                    if let Some(s) = app.action_sheet.as_mut() {
                                        s.push_log(format!("[{}] {}", ev.stage, ev.message));
                                        s.progress = Some(ActionProgress {
                                            stage: ev.stage,
                                            current: ev.current,
                                            total: ev.total,
                                            message: ev.message,
                                        });
                                    }
                                }
                                ActionMsg::Done(res) => {
                                    finished = true;
                                    app.action_worker_done = None;
                                    if let Some(s) = app.action_sheet.as_mut() {
                                        s.running = false;
                                        s.cancel = None;
                                        match &res {
                                            Ok(()) => {
                                                let ok_msg = format!(
                                                    "{} completed successfully.",
                                                    cmd_id.cli_name()
                                                );
                                                s.push_log(ok_msg.clone());
                                                s.last_result = Some(Ok(ok_msg));
                                            }
                                            Err(err) => {
                                                s.push_log(format!("Error: {err}"));
                                                s.last_result = Some(Err(err.clone()));
                                            }
                                        }
                                    }
                                    if res.is_ok() && cmd_id == CommandId::Models {
                                        app.refresh_models_status(cx);
                                    }
                                    if res.is_ok() && should_reload {
                                        if let Some(root) = target_archive.clone() {
                                            if app.active_archive.as_deref() == Some(root.as_path())
                                            {
                                                app.open_archive(root, cx);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        cx.notify();
                    });
                }
                if disconnected && !finished {
                    finished = true;
                    let _ = this.update(cx, |app, cx| {
                        if app.action_job_gen != job_gen {
                            return;
                        }
                        app.action_worker_done = None;
                        if let Some(s) = app.action_sheet.as_mut() {
                            s.running = false;
                            s.cancel = None;
                            let err = format!("{} worker exited unexpectedly", cmd_id.cli_name());
                            s.push_log(format!("Error: {err}"));
                            s.last_result = Some(Err(err));
                            cx.notify();
                        }
                    });
                }
                if finished {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
        .detach();
    }

    /// Opens the `⌘K` Command Palette.
    pub fn open_palette(&mut self, cx: &mut Context<Self>) {
        self.grid.search_focused = false;
        self.help_state.search_focused = false;
        self.species_tally.query_focused = false;
        self.locations.input_focused = false;
        self.locations.active_subdir_input = None;
        self.palette.open();
        cx.notify();
    }

    /// Closes the `⌘K` Command Palette.
    pub fn close_palette(&mut self, cx: &mut Context<Self>) {
        self.palette.close();
        cx.notify();
    }

    /// Toggles the `⌘K` Command Palette open or closed.
    pub fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        if self.palette.is_open {
            self.palette.close();
        } else {
            self.palette.open();
        }
        cx.notify();
    }

    /// Switches to the Help Guide and selects `topic`.
    pub fn open_help_topic(&mut self, topic: HelpTopic, cx: &mut Context<Self>) {
        self.help_state.selected_topic = topic;
        self.active_view = ActiveView::HelpGuide;
        cx.notify();
    }

    /// Executes a selected entry from the `⌘K` Command Palette and closes the palette.
    pub fn execute_palette_item(&mut self, item: &PaletteItem, cx: &mut Context<Self>) {
        self.palette.close();
        match item.kind {
            PaletteItemKind::View(view) => self.set_active_view(view, cx),
            PaletteItemKind::Action(cmd_id) => self.open_action_sheet(cmd_id, cx),
            PaletteItemKind::Help(topic) => self.open_help_topic(topic, cx),
        }
    }

    /// Blocks until all previously queued writes on `avicull-db-writer` have finished,
    /// then absorbs any dirty catalog roots (including parent-rollup child roots) recorded
    /// immediately on commit by the worker thread.
    pub fn drain_db_writer(&mut self) {
        if let Some(rx) = self.send_db_barrier() {
            let _ = rx.recv_timeout(Duration::from_secs(10));
        }
        self.absorb_pending_dirty_roots();
    }

    /// Moves worker-recorded dirty catalog roots into the UI sync coordinator.
    ///
    /// Roots are removed from the pending queue as they are absorbed, so barriers and later
    /// archive switches never re-mark already-rendered catalogs dirty.
    fn absorb_pending_dirty_roots(&mut self) -> usize {
        let committed_roots = self
            .pending_dirty_roots
            .lock()
            .map(|mut guard| guard.take())
            .unwrap_or_default();
        let count = committed_roots.len();
        for root in committed_roots {
            self.html_sync.mark_dirty(root);
        }
        count
    }

    /// Number of worker-recorded dirty roots awaiting absorption into the UI sync coordinator.
    #[must_use]
    pub fn pending_dirty_root_count(&self) -> usize {
        self.pending_dirty_roots
            .lock()
            .map_or(0, |guard| guard.len())
    }

    /// Monotonic counter of review-diff-relevant edits used to detect in-flight preview races.
    #[must_use]
    pub fn review_diff_version(&self) -> u64 {
        self.review_diff_version
    }

    fn bump_review_diff_version(&mut self) {
        self.review_diff_version = self.review_diff_version.wrapping_add(1);
    }

    /// Marks any existing review diff preview stale after a successful snapshot edit.
    fn invalidate_review_diff(&mut self) {
        self.bump_review_diff_version();
        if !self.review_diff.rows.is_empty() {
            self.review_diff.stale = true;
        }
        self.review_diff.selected_to_apply.clear();
    }

    fn absorb_dirty_and_reschedule(&mut self, cx: &mut Context<Self>) {
        if self.is_quitting {
            return;
        }
        let absorbed = self.absorb_pending_dirty_roots();
        if absorbed > 0 {
            self.schedule_debounced_html_sync(cx);
        }
    }

    /// Synchronously flushes all dirty HTML catalog roots to disk after draining pending DB writes.
    ///
    /// Explicit synchronous helper for tests and imperative callers; interactive UI click
    /// handlers and `on_app_quit` use the background orchestration instead.
    ///
    /// # Errors
    /// Returns the first error encountered while regenerating any dirty root.
    pub fn flush_html_now(&mut self) -> Result<Vec<PathBuf>> {
        self.drain_db_writer();
        self.html_sync.flush_all()
    }

    /// Updates the catalog grid status filter pill and recomputes filtered indices.
    pub fn set_grid_status_filter(&mut self, filter: StatusFilter, cx: &mut Context<Self>) {
        self.grid.status_filter = filter;
        if let Some(snap) = self.snapshot.clone() {
            self.grid.recompute(&snap);
        }
        cx.notify();
    }

    /// Updates the catalog grid category filter and recomputes filtered indices.
    pub fn set_grid_category_filter(
        &mut self,
        category: Option<AssetCategory>,
        cx: &mut Context<Self>,
    ) {
        self.grid.category_filter = category;
        if let Some(snap) = self.snapshot.clone() {
            self.grid.recompute(&snap);
        }
        cx.notify();
    }

    /// Updates the catalog grid subdirectory/trip filter and recomputes filtered indices.
    pub fn set_grid_subdirectory_filter(&mut self, subdir: Option<String>, cx: &mut Context<Self>) {
        self.grid.subdirectory_filter = subdir;
        if let Some(snap) = self.snapshot.clone() {
            self.grid.recompute(&snap);
        }
        cx.notify();
    }

    /// Updates the catalog grid search query and recomputes filtered indices.
    pub fn set_grid_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.grid.search_query = query;
        if let Some(snap) = self.snapshot.clone() {
            self.grid.recompute(&snap);
        }
        cx.notify();
    }

    /// Resets all catalog grid filters back to defaults.
    pub fn reset_grid_filters(&mut self, cx: &mut Context<Self>) {
        self.grid.status_filter = StatusFilter::All;
        self.grid.category_filter = None;
        self.grid.subdirectory_filter = None;
        self.grid.search_query.clear();
        if let Some(snap) = self.snapshot.clone() {
            self.grid.recompute(&snap);
        }
        cx.notify();
    }

    /// Handles left-clicking a card in the virtualized catalog grid.
    pub fn handle_grid_card_click(
        &mut self,
        pos: usize,
        shift: bool,
        cmd: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        self.grid.search_focused = false;
        if shift {
            self.grid.extend_select(pos, &snap);
        } else if cmd {
            self.grid.toggle_select(pos, &snap);
        } else {
            self.grid.select_single(pos, &snap);
        }
        if let Some(row) = self.grid.active_row(&snap) {
            self.inspector.species_category = row.category.clone();
        }
        cx.notify();
    }

    /// Toggles automatic lazy-loading of evicted (`SF_DATALESS`) thumbnails on scroll.
    pub fn toggle_lazy_load_evicted(&mut self, cx: &mut Context<Self>) {
        self.grid.lazy_load_evicted = !self.grid.lazy_load_evicted;
        if self.grid.lazy_load_evicted {
            self.grid_cache.clear_negative_cache();
        }
        cx.notify();
    }

    /// Handles double-clicking a card in the virtualized catalog grid.
    ///
    /// For cloud-evicted (`SF_DATALESS`) thumbnails, attempts to load the cached
    /// thumbnail and hydrate the underlying file locally.
    pub fn handle_grid_card_double_click(&mut self, pos: usize, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let Some(&row_idx) = self.grid.filtered_indices.get(pos) else {
            return;
        };
        let Some(row) = snap.rows.get(row_idx).cloned() else {
            return;
        };
        if !row.is_evicted {
            return;
        }
        self.grid_cache.clear_negative_cache();
        self.grid_cache.request(
            format!("grid:{}", row.bundle_id),
            row.clone(),
            snap.archive_root.clone(),
            false,
            self.grid.viewport_generation,
        );
        self.hydrate_single_file(row.primary_image, cx);
    }

    /// Opens the high-resolution Loupe overlay for the currently active grid item.
    pub fn open_loupe_for_active(&mut self, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot.as_ref() else {
            return;
        };
        let Some(row_index) = self.grid.active_row_index() else {
            return;
        };
        let Some(row) = snap.rows.get(row_index) else {
            return;
        };
        self.grid.search_focused = false;
        self.loupe = Some(LoupeState {
            bundle_id: row.bundle_id.clone(),
            row_index,
        });
        cx.notify();
    }

    fn sync_loupe_to_active(&mut self) {
        let Some(snap) = self.snapshot.as_ref() else {
            return;
        };
        if let (Some(loupe), Some(row_index)) = (&mut self.loupe, self.grid.active_row_index()) {
            if let Some(row) = snap.rows.get(row_index) {
                loupe.bundle_id = row.bundle_id.clone();
                loupe.row_index = row_index;
            }
        }
    }

    /// Steps the active selection and open Loupe by `delta`.
    pub fn step_loupe(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let _ = self.grid.move_active(delta, &snap);
        self.sync_loupe_to_active();
        cx.notify();
    }

    /// Focuses the Inspector species autocomplete input, ensuring the Inspector is visible.
    pub fn focus_species_autocomplete(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.right_inspector_open {
            self.prefs.right_inspector_open = true;
            self.save_prefs_if_enabled();
        }
        self.grid.search_focused = false;
        let active_row = self.snapshot.as_ref().and_then(|s| self.grid.active_row(s));
        self.inspector
            .focus_species_input(active_row, self.taxonomy.as_deref());
        cx.notify();
    }

    /// Opens an external URL in the default browser off the UI thread and reports failures asynchronously.
    pub fn open_external_url(&mut self, url: String, cx: &mut Context<Self>) {
        let task = cx
            .background_executor()
            .spawn(async move { open_url(&url).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            if let Err(err) = task.await {
                let _ = this.update(cx, |app, cx| {
                    if let Some(s) = app.action_sheet.as_mut() {
                        s.push_log(format!("Failed to open browser: {err}"));
                    }
                    app.push_toast(ToastLevel::Error, "Could not open browser", Some(err), cx);
                });
            }
        })
        .detach();
    }

    /// Reveals `path` in macOS Finder off the UI thread.
    pub fn reveal_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let task = cx
            .background_executor()
            .spawn(async move { reveal_in_finder(&path).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            if let Err(err) = task.await {
                let _ = this.update(cx, |app, cx| {
                    app.push_toast(ToastLevel::Error, "Reveal in Finder failed", Some(err), cx);
                });
            }
        })
        .detach();
    }

    /// Hydrates a single cloud-evicted (`SF_DATALESS`) file off the UI thread.
    pub fn hydrate_single_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.push_toast(ToastLevel::Info, "Hydrating file from cloud…", None, cx);
        let req_gen = self.archive_load_gen;
        let task = cx.background_executor().spawn(async move {
            hydrate_dataless_files(&[path], None, None).map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |app, cx| {
                if app.archive_load_gen != req_gen {
                    return;
                }
                match res {
                    Ok(stats) if stats.hydrated > 0 => {
                        app.grid_cache.clear_negative_cache();
                        app.loupe_cache.clear_negative_cache();
                        app.push_toast(ToastLevel::Success, "File hydrated locally", None, cx);
                        if let Some(root) = app.active_archive.clone() {
                            app.open_archive(root, cx);
                        }
                    }
                    Ok(_) => {
                        app.push_toast(ToastLevel::Warning, "File could not be hydrated", None, cx);
                    }
                    Err(err) => {
                        app.push_toast(ToastLevel::Error, "Hydration failed", Some(err), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Validates the currently active bundle as human-approved on the serialized DB worker.
    pub fn validate_active_bundle(&mut self, advance: bool, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let Some(row) = self.grid.active_row(&snap).cloned() else {
            return;
        };
        self.bump_review_diff_version();
        let propagate_burst = self.inspector.propagate_burst;
        let targets = collect_target_indices(&snap, &row, propagate_burst);
        let prev_rows = snapshot_rows(&snap, &targets);
        let active_id = row.bundle_id.clone();

        // Optimistic UI update.
        self.apply_optimistic_rows(&targets, |r| {
            r.review_state = ReviewState::HumanValidated;
            r.is_user_override = true;
        });
        if advance {
            self.advance_after_optimistic_edit(&active_id);
        }
        cx.notify();

        let req_gen = self.archive_load_gen;
        let (reply_tx, reply_rx) = mpsc::channel();
        let _ = self.db_writer.send(DbWriteJob::Validate {
            manifest_path: snap.manifest_path.clone(),
            operating_root: snap.archive_root.clone(),
            mode: snap.mode,
            bundle_id: row.bundle_id.clone(),
            propagate_burst,
            reply: reply_tx,
        });

        let wait_task = cx
            .background_executor()
            .spawn(async move { reply_rx.recv().map_err(|_| "DB writer stopped".to_string()) });
        cx.spawn(async move |this, cx| {
            let result = wait_task.await.and_then(|inner| inner);
            let _ = this.update(cx, |app, cx| {
                if app.archive_load_gen != req_gen {
                    if result.is_ok() {
                        app.absorb_dirty_and_reschedule(cx);
                    }
                    return;
                }
                match result {
                    Ok(outcome) => {
                        app.finish_edit_outcome(outcome, "Validated", cx);
                    }
                    Err(err) => {
                        app.absorb_dirty_and_reschedule(cx);
                        app.rollback_rows(&prev_rows);
                        app.push_toast(ToastLevel::Error, "Validation failed", Some(err), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Validates all currently selected bundles in one serialized DB job with a single undo entry.
    pub fn validate_selected_bundles(&mut self, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let ids: Vec<String> = self.grid.selected_bundle_ids.iter().cloned().collect();
        if ids.is_empty() {
            return;
        }
        self.bump_review_diff_version();
        let targets: Vec<usize> = snap
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| self.grid.selected_bundle_ids.contains(&r.bundle_id))
            .map(|(i, _)| i)
            .collect();
        let prev_rows = snapshot_rows(&snap, &targets);
        let req_gen = self.archive_load_gen;
        self.apply_optimistic_rows(&targets, |r| {
            r.review_state = ReviewState::HumanValidated;
            r.is_user_override = true;
        });
        cx.notify();

        let (reply_tx, reply_rx) = mpsc::channel();
        let _ = self.db_writer.send(DbWriteJob::ValidateBatch {
            manifest_path: snap.manifest_path.clone(),
            operating_root: snap.archive_root.clone(),
            mode: snap.mode,
            bundle_ids: ids,
            reply: reply_tx,
        });
        let wait_task = cx
            .background_executor()
            .spawn(async move { reply_rx.recv().map_err(|_| "DB writer stopped".to_string()) });
        cx.spawn(async move |this, cx| {
            let recv_res = wait_task.await;
            let _ = this.update(cx, |app, cx| {
                let (outcomes, maybe_err) = match recv_res {
                    Ok(pair) => pair,
                    Err(err) => (Vec::new(), Some(err)),
                };
                if app.archive_load_gen != req_gen {
                    app.absorb_dirty_and_reschedule(cx);
                    return;
                }
                if let Some(err) = maybe_err {
                    let committed_ids: std::collections::HashSet<String> = outcomes
                        .iter()
                        .flat_map(|o| o.updated.iter().map(|(d, _)| d.bundle_id.clone()))
                        .collect();
                    let uncommitted_prev: Vec<_> = prev_rows
                        .into_iter()
                        .filter(|(_, r)| !committed_ids.contains(&r.bundle_id))
                        .collect();
                    app.rollback_rows(&uncommitted_prev);
                    app.push_batch_outcomes(outcomes, "Validated", false, cx);
                    app.absorb_dirty_and_reschedule(cx);
                    app.push_toast(ToastLevel::Error, "Batch validation failed", Some(err), cx);
                } else {
                    app.push_batch_outcomes(outcomes, "Validated", true, cx);
                }
            });
        })
        .detach();
    }

    /// Applies the top-N AI prediction candidate (`0..3`) to the active bundle.
    pub fn apply_candidate_index(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let Some(row) = self.grid.active_row(&snap).cloned() else {
            return;
        };
        let Some(pred) = row.top_predictions.get(idx) else {
            return;
        };
        let cat = row.category.as_str().to_string();
        let species = pred.common_name.clone();
        self.apply_species_correction(&cat, &species, false, cx);
    }

    /// Commits the current Inspector species autocomplete selection (or typed text).
    ///
    /// When 2+ items are selected, applies the correction to every selected bundle.
    pub fn commit_inspector_species(&mut self, advance: bool, cx: &mut Context<Self>) {
        let (cat, species) = if let Some(m) = self.inspector.selected_suggestion() {
            (m.category.clone(), m.common_name.clone())
        } else {
            let typed = self.inspector.species_query.trim().to_string();
            if typed.is_empty() {
                if advance {
                    self.validate_active_bundle(true, cx);
                }
                return;
            }
            (self.inspector.species_category.as_str().to_string(), typed)
        };
        self.apply_species_correction_to_selection_or_active(&cat, &species, advance, cx);
    }

    /// Blurs/clears the Inspector species input and applies the correction to all selected
    /// bundles when 2+ items are selected, or to the active bundle otherwise.
    pub fn apply_species_correction_to_selection_or_active(
        &mut self,
        category: &str,
        new_species: &str,
        advance: bool,
        cx: &mut Context<Self>,
    ) {
        self.inspector.blur_species_input();
        self.inspector.species_query.clear();
        self.inspector.taxonomy_suggestions.clear();
        if self.grid.selected_bundle_ids.len() >= 2 {
            self.apply_species_correction_to_selected(category, new_species, cx);
        } else {
            self.apply_species_correction(category, new_species, advance, cx);
        }
    }

    /// Applies a species correction to every bundle in `selected_bundle_ids`.
    pub fn apply_species_correction_to_selected(
        &mut self,
        category: &str,
        new_species: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let ids: Vec<String> = self.grid.selected_bundle_ids.iter().cloned().collect();
        if ids.is_empty() {
            return;
        }
        self.bump_review_diff_version();
        let targets: Vec<usize> = snap
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| ids.iter().any(|id| id == &r.bundle_id))
            .map(|(i, _)| i)
            .collect();
        let prev_rows = snapshot_rows(&snap, &targets);
        let opt_species = new_species.to_string();
        let opt_slug = avicull::organizer::sanitize_species_slug(new_species);
        let opt_cat = category.to_string();

        self.apply_optimistic_rows(&targets, |r| {
            r.assigned_species.clone_from(&opt_species);
            r.assigned_species_slug.clone_from(&opt_slug);
            r.review_state = ReviewState::HumanCorrected;
            r.is_user_override = true;
            r.routing_tier = RoutingTier::ConfirmedSpecies;
            let Ok(parsed) = opt_cat.parse::<AssetCategory>();
            r.category = parsed;
        });
        cx.notify();

        let label = format!("Set {new_species}");
        let req_gen = self.archive_load_gen;
        let (reply_tx, reply_rx) = mpsc::channel();
        let _ = self.db_writer.send(DbWriteJob::CorrectBatch {
            manifest_path: snap.manifest_path.clone(),
            operating_root: snap.archive_root.clone(),
            mode: snap.mode,
            bundle_ids: ids,
            category: category.to_string(),
            new_species: new_species.to_string(),
            reply: reply_tx,
        });
        let wait_task = cx
            .background_executor()
            .spawn(async move { reply_rx.recv().map_err(|_| "DB writer stopped".to_string()) });
        cx.spawn(async move |this, cx| {
            let recv_res = wait_task.await;
            let _ = this.update(cx, |app, cx| {
                let (outcomes, maybe_err) = match recv_res {
                    Ok(pair) => pair,
                    Err(err) => (Vec::new(), Some(err)),
                };
                if app.archive_load_gen != req_gen {
                    app.absorb_dirty_and_reschedule(cx);
                    return;
                }
                if let Some(err) = maybe_err {
                    let committed_ids: std::collections::HashSet<String> = outcomes
                        .iter()
                        .flat_map(|o| o.updated.iter().map(|(d, _)| d.bundle_id.clone()))
                        .collect();
                    let uncommitted_prev: Vec<_> = prev_rows
                        .into_iter()
                        .filter(|(_, r)| !committed_ids.contains(&r.bundle_id))
                        .collect();
                    app.rollback_rows(&uncommitted_prev);
                    app.push_batch_outcomes(outcomes, &label, false, cx);
                    app.absorb_dirty_and_reschedule(cx);
                    app.push_toast(ToastLevel::Error, "Batch correction failed", Some(err), cx);
                } else {
                    app.push_batch_outcomes(outcomes, &label, true, cx);
                }
            });
        })
        .detach();
    }

    /// Applies a species correction on the serialized DB worker with optimistic update & rollback.
    pub fn apply_species_correction(
        &mut self,
        category: &str,
        new_species: &str,
        advance: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(snap) = self.snapshot.clone() else {
            return;
        };
        let Some(row) = self.grid.active_row(&snap).cloned() else {
            return;
        };
        self.bump_review_diff_version();
        let propagate_burst = self.inspector.propagate_burst;
        let targets = collect_target_indices(&snap, &row, propagate_burst);
        let prev_rows = snapshot_rows(&snap, &targets);
        let active_id = row.bundle_id.clone();
        let opt_species = new_species.to_string();
        let opt_slug = avicull::organizer::sanitize_species_slug(new_species);
        let opt_cat = category.to_string();

        self.apply_optimistic_rows(&targets, |r| {
            r.assigned_species.clone_from(&opt_species);
            r.assigned_species_slug.clone_from(&opt_slug);
            r.review_state = ReviewState::HumanCorrected;
            r.is_user_override = true;
            r.routing_tier = RoutingTier::ConfirmedSpecies;
            let Ok(parsed) = opt_cat.parse::<AssetCategory>();
            r.category = parsed;
        });
        if advance {
            self.advance_after_optimistic_edit(&active_id);
        }
        cx.notify();

        let req_gen = self.archive_load_gen;
        let (reply_tx, reply_rx) = mpsc::channel();
        let _ = self.db_writer.send(DbWriteJob::Correct {
            manifest_path: snap.manifest_path.clone(),
            operating_root: snap.archive_root.clone(),
            mode: snap.mode,
            bundle_id: row.bundle_id.clone(),
            category: category.to_string(),
            new_species: new_species.to_string(),
            propagate_burst,
            reply: reply_tx,
        });

        let label = format!("Set {new_species}");
        let wait_task = cx
            .background_executor()
            .spawn(async move { reply_rx.recv().map_err(|_| "DB writer stopped".to_string()) });
        cx.spawn(async move |this, cx| {
            let result = wait_task.await.and_then(|inner| inner);
            let _ = this.update(cx, |app, cx| {
                if app.archive_load_gen != req_gen {
                    if result.is_ok() {
                        app.absorb_dirty_and_reschedule(cx);
                    }
                    return;
                }
                match result {
                    Ok(outcome) => app.finish_edit_outcome(outcome, &label, cx),
                    Err(err) => {
                        app.absorb_dirty_and_reschedule(cx);
                        app.rollback_rows(&prev_rows);
                        app.push_toast(ToastLevel::Error, "Correction failed", Some(err), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Reverts the most recent edit or location batch on the serialized DB worker (`⌘Z`).
    pub fn undo_last_edit(&mut self, cx: &mut Context<Self>) {
        let Some(batch) = self.undo_stack.pop() else {
            return;
        };
        if batch.is_empty() {
            return;
        }
        self.bump_review_diff_version();
        let req_gen = self.archive_load_gen;
        let edits_bg = batch.edits.clone();
        let locations_bg = batch.locations.clone();
        let db_tx = self.db_writer.clone();
        let wait_task = cx.background_executor().spawn(async move {
            let mut combined = CombinedUndoOutcome::default();
            if !edits_bg.is_empty() {
                let (reply_tx, reply_rx) = mpsc::channel();
                if db_tx
                    .send(DbWriteJob::Undo {
                        entries: edits_bg,
                        reply: reply_tx,
                    })
                    .is_err()
                {
                    combined.transport_error = Some("DB writer stopped".to_string());
                } else {
                    match reply_rx.recv() {
                        Ok(report) => combined.edit_report = Some(report),
                        Err(_) => combined.transport_error = Some("DB writer stopped".to_string()),
                    }
                }
            }
            if !locations_bg.is_empty() {
                if combined.transport_error.is_some() {
                    combined.location_not_attempted = true;
                } else {
                    let (reply_tx, reply_rx) = mpsc::channel();
                    if db_tx
                        .send(DbWriteJob::UndoLocation {
                            entries: locations_bg,
                            reply: reply_tx,
                        })
                        .is_err()
                    {
                        combined.transport_error = Some("DB writer stopped".to_string());
                    } else {
                        match reply_rx.recv() {
                            Ok(report) => combined.location_report = Some(report),
                            Err(_) => {
                                combined.transport_error = Some("DB writer stopped".to_string());
                            }
                        }
                    }
                }
            }
            combined
        });

        cx.spawn(async move |this, cx| {
            let outcome = wait_task.await;
            let _ = this.update(cx, |app, cx| {
                if app.archive_load_gen != req_gen {
                    app.absorb_dirty_and_reschedule(cx);
                    return;
                }
                let reverted_edit_indices = outcome.reverted_edit_indices().to_vec();
                let reverted_location_indices = outcome.reverted_location_indices().to_vec();
                if !reverted_edit_indices.is_empty() {
                    let reverted_edits: Vec<BundleUndoEntry> = batch
                        .edits
                        .iter()
                        .enumerate()
                        .filter(|(idx, _)| reverted_edit_indices.contains(idx))
                        .map(|(_, entry)| entry.clone())
                        .collect();
                    app.apply_undo_to_snapshot(&reverted_edits);
                }
                if !reverted_location_indices.is_empty() {
                    app.restore_location_undo_snapshot_subset(
                        &batch,
                        &reverted_location_indices,
                    );
                    app.locations.status_message = None;
                    app.locations.resolved_preview = None;
                }
                if !reverted_edit_indices.is_empty() || !reverted_location_indices.is_empty() {
                    app.invalidate_review_diff();
                }
                app.absorb_dirty_and_reschedule(cx);

                let failures = outcome.failures();
                if failures.is_empty() {
                    app.push_toast(ToastLevel::Info, "Undid last edit", None, cx);
                    cx.notify();
                    return;
                }
                let only_transport_failure = outcome.transport_error.is_some()
                    && outcome.reverted_count() == 0
                    && outcome.edit_report.is_none()
                    && outcome.location_report.is_none();
                if only_transport_failure {
                    app.undo_stack.push(batch.clone());
                }
                let batch_desc = format!(
                    "batch with {} edit(s) and {} location(s)",
                    batch.edits.len(),
                    batch.locations.len()
                );
                let failure_text = failures.join("; ");
                let detail = if outcome.reverted_count() > 0 {
                    format!(
                        "Partial rollback: reverted {} of {} entries in {batch_desc}; failures: {failure_text}. Failed entries may be partially mutated; reload the archive if state looks inconsistent.",
                        outcome.reverted_count(),
                        batch.len()
                    )
                } else {
                    format!(
                        "Rolled back 0 of {} entries in {batch_desc}; failures: {failure_text}. Failed entries may be partially mutated; reload the archive if state looks inconsistent.",
                        batch.len()
                    )
                };
                if !batch.locations.is_empty() || batch.edits.is_empty() {
                    app.locations.error = Some(format!("Undo failed: {detail}"));
                }
                app.push_toast(ToastLevel::Error, "Undo failed", Some(detail), cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn capture_location_undo_for_bundles(&self, bundle_ids: &[String]) -> UndoBatch {
        let mut batch = UndoBatch::default();
        let Some(snap) = self.snapshot.as_ref() else {
            return batch;
        };
        for bid in bundle_ids {
            batch
                .prior_bundle_locations
                .push((bid.clone(), snap.bundle_locations.get(bid).cloned()));
            if let Some(row) = snap.rows.iter().find(|r| r.bundle_id == *bid) {
                batch.push_prior_row(row);
            }
        }
        batch
    }

    fn capture_location_undo_for_directories(&self, directory_keys: &[String]) -> UndoBatch {
        let mut batch = UndoBatch::default();
        let Some(snap) = self.snapshot.as_ref() else {
            return batch;
        };
        for key in directory_keys {
            batch
                .prior_directory_locations
                .push((key.clone(), snap.directory_locations.get(key).cloned()));
            for row in &snap.rows {
                if directory_matches_row(row, key)
                    && !snap.bundle_locations.contains_key(&row.bundle_id)
                {
                    batch.push_prior_row(row);
                }
            }
        }
        batch
    }

    fn apply_bundle_locations_to_snapshot(
        &mut self,
        bundle_ids: &[String],
        resolved: &ResolvedLocation,
    ) {
        let Some(arc_snap) = self.snapshot.as_mut() else {
            return;
        };
        let snap = Arc::make_mut(arc_snap);
        for bid in bundle_ids {
            snap.bundle_locations.insert(bid.clone(), resolved.clone());
            if let Some(row) = snap.rows.iter_mut().find(|r| r.bundle_id == *bid) {
                if !is_exif_gps_row(row) {
                    row.location_name = Some(resolved.name.clone());
                    row.location_source = Some(resolved.source.clone());
                }
            }
        }
        let cloned = Arc::clone(arc_snap);
        self.grid.recompute(&cloned);
    }

    fn apply_directory_locations_to_snapshot(&mut self, updates: &[(String, ResolvedLocation)]) {
        let Some(arc_snap) = self.snapshot.as_mut() else {
            return;
        };
        let snap = Arc::make_mut(arc_snap);
        for (key, resolved) in updates {
            snap.directory_locations
                .insert(key.clone(), resolved.clone());
            for row in &mut snap.rows {
                if is_exif_gps_row(row) {
                    continue;
                }
                if directory_matches_row(row, key)
                    && !snap.bundle_locations.contains_key(&row.bundle_id)
                {
                    row.location_name = Some(resolved.name.clone());
                    row.location_source = Some(resolved.source.clone());
                }
            }
        }
        let cloned = Arc::clone(arc_snap);
        self.grid.recompute(&cloned);
    }

    fn restore_location_undo_snapshot_subset(
        &mut self,
        batch: &UndoBatch,
        reverted_indices: &[usize],
    ) {
        let mut reverted_bundle_ids = std::collections::HashSet::new();
        let mut reverted_directory_keys = std::collections::HashSet::new();
        for index in reverted_indices {
            let Some(entry) = batch.locations.get(*index) else {
                continue;
            };
            if let Some(bid) = &entry.bundle_id {
                reverted_bundle_ids.insert(bid.clone());
            }
            if let Some(key) = entry.directory_key.as_deref().filter(|k| !k.is_empty()) {
                reverted_directory_keys.insert(key.to_string());
            } else if let Some(key) = entry
                .child_directory_key
                .as_deref()
                .filter(|k| !k.is_empty() && *k != ".")
            {
                reverted_directory_keys.insert(key.to_string());
            }
        }
        let Some(arc_snap) = self.snapshot.as_mut() else {
            return;
        };
        let snap = Arc::make_mut(arc_snap);
        let mut reverted_row_ids: std::collections::HashSet<String> = reverted_bundle_ids.clone();
        for row in &snap.rows {
            if reverted_directory_keys
                .iter()
                .any(|key| directory_matches_row(row, key))
            {
                reverted_row_ids.insert(row.bundle_id.clone());
            }
        }
        for (bid, prior) in &batch.prior_bundle_locations {
            if !reverted_bundle_ids.contains(bid) {
                continue;
            }
            match prior {
                Some(loc) => {
                    snap.bundle_locations.insert(bid.clone(), loc.clone());
                }
                None => {
                    snap.bundle_locations.remove(bid);
                }
            }
        }
        for (key, prior) in &batch.prior_directory_locations {
            if !reverted_directory_keys.contains(key) {
                continue;
            }
            match prior {
                Some(loc) => {
                    snap.directory_locations.insert(key.clone(), loc.clone());
                }
                None => {
                    snap.directory_locations.remove(key);
                }
            }
        }
        for captured in &batch.prior_rows {
            if !reverted_row_ids.contains(&captured.bundle_id) {
                continue;
            }
            if let Some(row) = snap
                .rows
                .iter_mut()
                .find(|row| row.bundle_id == captured.bundle_id)
            {
                row.location_name = captured.location_name.clone();
                row.location_source = captured.location_source.clone();
            }
        }
        let cloned = Arc::clone(arc_snap);
        self.grid.recompute(&cloned);
    }

    fn advance_after_optimistic_edit(&mut self, previous_active_id: &str) {
        if let Some(snap) = self.snapshot.clone() {
            let active_unchanged = self
                .grid
                .active_row(&snap)
                .is_some_and(|row| row.bundle_id == previous_active_id);
            if active_unchanged {
                let _ = self.grid.advance_next(&snap);
            }
        }
        self.sync_loupe_to_active();
    }

    fn push_batch_outcomes(
        &mut self,
        outcomes: Vec<EditOutcome>,
        label: &str,
        emit_success_toast: bool,
        cx: &mut Context<Self>,
    ) {
        if outcomes.is_empty() {
            self.absorb_dirty_and_reschedule(cx);
            return;
        }
        let mut all_updated = Vec::new();
        let mut all_edits = Vec::new();
        for outcome in outcomes {
            all_updated.extend(outcome.updated);
            all_edits.extend(outcome.undo_entries);
        }
        let count = all_updated.len();
        self.apply_updated_pairs(&all_updated);
        if !all_edits.is_empty() {
            self.undo_stack.push(UndoBatch::from_edits(all_edits));
        }
        self.invalidate_review_diff();
        self.absorb_dirty_and_reschedule(cx);
        if emit_success_toast {
            let msg = if count > 1 {
                format!("{label} ({count} frames)")
            } else {
                label.to_string()
            };
            self.push_toast(ToastLevel::Success, msg, None, cx);
        }
        cx.notify();
    }

    fn finish_edit_outcome(&mut self, outcome: EditOutcome, label: &str, cx: &mut Context<Self>) {
        self.apply_updated_pairs(&outcome.updated);
        let count = outcome.updated.len();
        if !outcome.undo_entries.is_empty() {
            self.undo_stack
                .push(UndoBatch::from_edits(outcome.undo_entries));
        }
        self.invalidate_review_diff();
        self.absorb_dirty_and_reschedule(cx);
        let msg = if count > 1 {
            format!("{label} ({count} frames)")
        } else {
            label.to_string()
        };
        self.push_toast(ToastLevel::Success, msg, None, cx);
        cx.notify();
    }

    fn schedule_debounced_html_sync(&mut self, cx: &mut Context<Self>) {
        if self.is_quitting {
            return;
        }
        self.schedule_html_sync_in(HTML_SYNC_DEBOUNCE, cx);
    }

    fn schedule_html_sync_in(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if self.is_quitting {
            return;
        }
        self.html_debounce_gen = self.html_debounce_gen.wrapping_add(1);
        let gen = self.html_debounce_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let due_roots = this
                .update(cx, |app, _cx| {
                    if app.html_debounce_gen != gen {
                        Vec::new()
                    } else {
                        app.html_sync.take_due(Duration::ZERO)
                    }
                })
                .ok()
                .unwrap_or_default();
            for root in due_roots {
                let bg_root = root.clone();
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        let cfg = RenderCatalogConfig {
                            input: bg_root,
                            output_file: None,
                            trip_name: None,
                            mode: None,
                            no_thumbnails: false,
                        };
                        avicull::organizer::render_catalog_standalone(&cfg)
                            .map_err(|e| e.to_string())
                    })
                    .await;
                match res {
                    Ok(_) => {
                        let _ = this.update(cx, |app, _cx| {
                            app.html_sync_retries.remove(&root);
                        });
                    }
                    Err(err) => {
                        let _ = this.update(cx, |app, cx| {
                            app.html_sync.mark_dirty(root.clone());
                            let attempt = app.html_sync_retries.entry(root.clone()).or_insert(0);
                            *attempt = attempt.saturating_add(1);
                            let retry_delay = html_retry_delay(*attempt);
                            app.push_toast(
                                ToastLevel::Error,
                                "Background HTML refresh failed",
                                Some(format!("{err} (retrying in {}s)", retry_delay.as_secs())),
                                cx,
                            );
                            app.schedule_html_sync_in(retry_delay, cx);
                        });
                    }
                }
            }
        })
        .detach();
    }

    fn apply_optimistic_rows(
        &mut self,
        indices: &[usize],
        mutate: impl Fn(&mut avicull::catalog::service::CatalogRow),
    ) {
        let Some(arc_snap) = self.snapshot.as_mut() else {
            return;
        };
        let snap = Arc::make_mut(arc_snap);
        for &idx in indices {
            if let Some(row) = snap.rows.get_mut(idx) {
                mutate(row);
            }
        }
        let cloned = Arc::clone(arc_snap);
        self.grid.recompute(&cloned);
    }

    fn rollback_rows(&mut self, prev: &[(usize, avicull::catalog::service::CatalogRow)]) {
        let Some(arc_snap) = self.snapshot.as_mut() else {
            return;
        };
        let snap = Arc::make_mut(arc_snap);
        for (idx, old_row) in prev {
            if let Some(row) = snap.rows.get_mut(*idx) {
                *row = old_row.clone();
            }
        }
        let cloned = Arc::clone(arc_snap);
        self.grid.recompute(&cloned);
    }

    fn apply_updated_pairs(&mut self, updated: &[(BundleDecision, AssetBundle)]) {
        let Some(arc_snap) = self.snapshot.as_mut() else {
            return;
        };
        let snap = Arc::make_mut(arc_snap);
        let index_map = (updated.len() > 1).then(|| {
            snap.rows
                .iter()
                .enumerate()
                .map(|(i, r)| (r.bundle_id.clone(), i))
                .collect::<std::collections::HashMap<String, usize>>()
        });
        for (decision, bundle) in updated {
            let row_idx = if let Some(ref map) = index_map {
                map.get(bundle.bundle_id.as_str()).copied()
            } else {
                snap.rows
                    .iter()
                    .position(|r| r.bundle_id == bundle.bundle_id)
            };
            if let Some(row) = row_idx.and_then(|i| snap.rows.get_mut(i)) {
                row.primary_image = bundle.primary_image.clone();
                row.current_path = bundle.primary_image.clone();
                let (is_local, is_evicted) =
                    avicull::catalog::service::active_primary_locality(row.active_primary_path());
                row.is_local = is_local;
                row.is_evicted = is_evicted;
                row.assigned_species = decision.assigned_species_slug().replace('_', " ");
                row.assigned_species_slug = decision.assigned_species_slug().to_string();
                row.category = avicull::organizer::resolve_category_for_decision(decision);
                row.routing_tier = decision.routing_tier;
                row.review_state = decision.review_state;
                row.is_user_override = decision.is_user_override;
                row.confidence = decision.final_confidence;
            }
        }
        let cloned = Arc::clone(arc_snap);
        self.grid.recompute(&cloned);
    }

    fn apply_undo_to_snapshot(&mut self, entries: &[BundleUndoEntry]) {
        let Some(arc_snap) = self.snapshot.as_mut() else {
            return;
        };
        let snap = Arc::make_mut(arc_snap);
        let index_map = (entries.len() > 1).then(|| {
            snap.rows
                .iter()
                .enumerate()
                .map(|(i, r)| (r.bundle_id.clone(), i))
                .collect::<std::collections::HashMap<String, usize>>()
        });
        for entry in entries.iter().rev() {
            let row_idx = if let Some(ref map) = index_map {
                map.get(entry.bundle_id.as_str()).copied()
            } else {
                snap.rows
                    .iter()
                    .position(|r| r.bundle_id == entry.bundle_id)
            };
            if let Some(row) = row_idx.and_then(|i| snap.rows.get_mut(i)) {
                row.primary_image = entry
                    .previous_parent_bundle
                    .as_ref()
                    .map(|b| &b.primary_image)
                    .unwrap_or(&entry.previous_primary_path)
                    .clone();
                row.current_path = entry.previous_primary_path.clone();
                row.assigned_species = entry.previous_species_slug.replace('_', " ");
                row.assigned_species_slug = entry.previous_species_slug.clone();
                let Ok(cat) = entry.previous_category.parse::<AssetCategory>();
                row.category = cat;
                row.routing_tier = entry.previous_decision.routing_tier;
                row.review_state = entry.previous_decision.review_state;
                row.is_user_override = entry.previous_decision.is_user_override;
                row.confidence = entry.previous_decision.final_confidence;
            }
        }
        let cloned = Arc::clone(arc_snap);
        self.grid.recompute(&cloned);
    }

    /// Regenerates only the active archive's HTML catalog if dirty and opens `catalog.html`
    /// off the UI thread so unrelated dirty roots are not flushed and the UI never blocks.
    pub fn open_html_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.active_archive.clone() else {
            self.push_toast(ToastLevel::Warning, "No archive open", None, cx);
            return;
        };
        let initially_dirty = self.html_sync.is_dirty(&root);
        // Clear dirty before spawning so concurrent edits during rendering remain dirty.
        if initially_dirty {
            self.html_sync.clear_dirty(&root);
        }
        let barrier_rx = self.send_db_barrier();
        let gate = cx.background_executor().spawn(async move {
            if let Some(rx) = barrier_rx {
                let _ = rx.recv_timeout(Duration::from_secs(10));
            }
        });

        cx.spawn(async move |this, cx| {
            gate.await;
            let Ok(needs_flush) = this.update(cx, |app, _cx| {
                app.absorb_pending_dirty_roots();
                let mut needs = initially_dirty;
                if app.html_sync.is_dirty(&root) {
                    needs = true;
                    app.html_sync.clear_dirty(&root);
                }
                needs
            }) else {
                return;
            };
            let bg_root = root.clone();
            let open_task = cx.background_executor().spawn(async move {
                if needs_flush {
                    if let Err(err) = render_catalog_root(&bg_root) {
                        return Err((
                            "Failed to refresh catalog.html".to_string(),
                            err,
                            ToastLevel::Error,
                            true,
                        ));
                    }
                }
                let html_path = bg_root.join("catalog.html");
                if !html_path.exists() {
                    return Err((
                        "catalog.html not found — run Render Catalog first".to_string(),
                        html_path.display().to_string(),
                        ToastLevel::Warning,
                        false,
                    ));
                }
                if let Err(err) = open_path_in_default_app(&html_path) {
                    return Err((
                        "Could not open catalog.html".to_string(),
                        err.to_string(),
                        ToastLevel::Error,
                        false,
                    ));
                }
                Ok(())
            });
            if let Err((msg, detail, level, restore_dirty)) = open_task.await {
                let _ = this.update(cx, |app, cx| {
                    if restore_dirty {
                        app.html_sync.mark_dirty(root);
                    }
                    app.push_toast(level, msg, Some(detail), cx);
                });
            }
        })
        .detach();
    }

    /// Signals cooperative cancellation for the active background job, if present.
    pub fn cancel_active_job(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = &self.active_job {
            job.cancel.cancel();
            let label = job.label.clone();
            self.push_toast(
                ToastLevel::Warning,
                format!("Cancelling {label}…"),
                None,
                cx,
            );
        }
    }

    /// Returns live counts derived from the active [`CatalogSnapshot`].
    #[must_use]
    pub fn view_counts(&self) -> ViewCounts {
        let Some(snap) = &self.snapshot else {
            return ViewCounts::default();
        };
        let needs_review = snap
            .rows
            .iter()
            .filter(|r| r.routing_tier == RoutingTier::NeedsReview)
            .count();
        let evicted = snap.evicted_indices().len();
        let species = snap.species_tally().len();
        ViewCounts {
            total: snap.rows.len(),
            needs_review,
            species,
            evicted,
            has_rollup: !snap.child_sync_records.is_empty(),
        }
    }

    /// Returns the mode badge label for the active archive, if loaded.
    #[must_use]
    pub fn active_mode_badge(&self) -> Option<&'static str> {
        self.snapshot.as_ref().map(|s| mode_badge_label(s.mode))
    }

    /// Returns a concise location label for the title-bar location pill.
    #[must_use]
    pub fn active_location_summary(&self) -> Option<String> {
        let snap = self.snapshot.as_ref()?;
        let first_loc = snap
            .rows
            .iter()
            .find_map(|r| r.location_name.as_deref().filter(|s| !s.trim().is_empty()));
        first_loc.map(str::to_string)
    }

    /// Returns a subtle cache occupancy readout for the bottom status bar.
    #[must_use]
    pub fn cache_summary_text(&self) -> String {
        let grid = self.grid_cache.stats();
        let loupe = self.loupe_cache.stats();
        let bytes = grid.bytes_used.saturating_add(loupe.bytes_used);
        let entries = grid.entry_count.saturating_add(loupe.entry_count);
        #[allow(clippy::cast_precision_loss)]
        let mb = (bytes as f64) / (1024.0 * 1024.0);
        format!("Cache {mb:.1} MB · {entries} items")
    }

    fn record_recent_archive(&mut self, path: PathBuf) {
        self.prefs.recent_archives.retain(|p| p != &path);
        self.prefs.recent_archives.insert(0, path);
        self.prefs.recent_archives.truncate(MAX_RECENT_ARCHIVES);
    }

    fn save_prefs_if_enabled(&self) {
        if self.persist_prefs {
            match &self.prefs_writer {
                Some(writer) => writer.request_save(&self.prefs),
                None => {
                    let _ = self.prefs.save();
                }
            }
        }
    }

    /// Waits bounded for queued preference saves to finish (call off the UI thread or in tests).
    pub fn flush_prefs_persistence(&self) {
        if let Some(writer) = &self.prefs_writer {
            writer.flush();
        }
    }

    /// Cancels active jobs and returns a background shutdown task that drains/flushes dirty
    /// catalogs and preferences before process exit. Safe for `on_app_quit` to await.
    ///
    /// Preference flushing starts immediately on its own thread with an independent
    /// [`QUIT_SHUTDOWN_BUDGET`] slice so a slow or saturated DB barrier can never starve it.
    pub fn prepare_for_quit(&mut self, cx: &mut Context<Self>) -> gpui::Task<()> {
        self.is_quitting = true;
        self.archive_load_gen = self.archive_load_gen.wrapping_add(1);
        let mut worker_done: Vec<mpsc::Receiver<()>> = Vec::new();
        if let Some(done_rx) = self.action_worker_done.take() {
            worker_done.push(done_rx);
        }
        worker_done.append(&mut self.retired_action_worker_done);
        self.invalidate_action_sheet_job(
            "Cancelled for application quit",
            "Application quit while a job is still running",
        );
        if let Some(job) = self.active_job.take() {
            job.cancel.cancel();
        }
        let prefs_writer = self.prefs_writer.clone();
        let (prefs_flush_done, prefs_flush_fallback) = match prefs_writer.as_ref() {
            Some(writer) => {
                let worker_writer = Arc::clone(writer);
                let (done_tx, done_rx) = mpsc::channel();
                let spawned = thread::Builder::new()
                    .name("avicull-prefs-quit".to_string())
                    .spawn(move || {
                        worker_writer.flush_timeout(QUIT_SHUTDOWN_BUDGET);
                        let _ = done_tx.send(());
                    })
                    .is_ok();
                if spawned {
                    (Some(done_rx), None)
                } else {
                    (None, Some(Arc::clone(writer)))
                }
            }
            None => (None, None),
        };
        let pending_dirty_roots = Arc::clone(&self.pending_dirty_roots);
        let mut dirty_roots = self.html_sync.take_due(Duration::ZERO);
        let barrier_rx = self.send_db_barrier();
        cx.background_executor().spawn(async move {
            let deadline = Instant::now() + QUIT_SHUTDOWN_BUDGET;
            if let Some(writer) = prefs_flush_fallback {
                writer.flush_timeout(QUIT_SHUTDOWN_BUDGET);
            }
            let wait_budget = QUIT_SHUTDOWN_BUDGET / 3;
            let worker_wait_deadline = Instant::now() + wait_budget;
            let mut worker_still_running = false;
            for done_rx in worker_done {
                let remaining = worker_wait_deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    worker_still_running = true;
                    break;
                }
                match done_rx.recv_timeout(remaining) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        worker_still_running = true;
                        break;
                    }
                }
            }
            if let Some(rx) = barrier_rx {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if !remaining.is_zero() {
                    let _ = rx.recv_timeout(remaining);
                }
            }
            if let Ok(mut guard) = pending_dirty_roots.lock() {
                for root in guard.take() {
                    if !dirty_roots.contains(&root) {
                        dirty_roots.push(root);
                    }
                }
            }
            dirty_roots.sort();
            if let Some(done_rx) = prefs_flush_done {
                let _ = done_rx.recv_timeout(QUIT_SHUTDOWN_BUDGET);
            }
            if worker_still_running {
                // Never render catalogs against a manifest a live worker may still mutate.
                return;
            }
            for root in &dirty_roots {
                if Instant::now() >= deadline {
                    break;
                }
                let _ = render_catalog_root(root);
            }
        })
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;

        if mods.platform && key == "k" {
            self.toggle_palette(cx);
            cx.stop_propagation();
            return;
        }
        if mods.platform && (key == "b" || key == "\\") {
            self.toggle_sidebar(cx);
            cx.stop_propagation();
            return;
        }

        if key == "escape" {
            if self.palette.is_open {
                self.close_palette(cx);
            } else if self.active_action_sheet.is_some() {
                self.close_action_sheet(cx);
            } else if self.loupe.is_some() {
                self.loupe = None;
                cx.notify();
            } else if self.inspector.species_input_focused {
                self.inspector.blur_species_input();
                cx.notify();
            } else if self.grid.search_focused {
                self.grid.search_focused = false;
                cx.notify();
            } else if self.help_state.search_focused {
                self.help_state.search_focused = false;
                cx.notify();
            } else if self.species_tally.query_focused {
                self.species_tally.query_focused = false;
                cx.notify();
            } else if self.locations.input_focused || self.locations.active_subdir_input.is_some() {
                self.locations.input_focused = false;
                self.locations.active_subdir_input = None;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        if self.palette.is_open {
            if let Some(item) = self.palette.handle_key(event) {
                self.execute_palette_item(&item, cx);
            } else {
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        if let Some(cmd_id) = self.active_action_sheet {
            if let Some(desc) = self.commands.iter().find(|d| d.id == cmd_id).cloned() {
                if let Some(sheet) = self.action_sheet.as_mut() {
                    if sheet.handle_key_event(event, &desc) {
                        cx.notify();
                    }
                }
            }
            cx.stop_propagation();
            return;
        }

        if self.active_view == ActiveView::SpeciesTally && self.species_tally.query_focused {
            match key {
                "backspace" => {
                    self.species_tally.query.pop();
                    cx.notify();
                }
                "space" => {
                    self.species_tally.query.push(' ');
                    cx.notify();
                }
                _ if !mods.platform && !mods.control && !mods.alt => {
                    append_printable_key(&mut self.species_tally.query, event);
                    cx.notify();
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        if self.active_view == ActiveView::Locations {
            if let Some(ref key_name) = self.locations.active_subdir_input.clone() {
                let entry = self
                    .locations
                    .subdir_inputs
                    .entry(key_name.clone())
                    .or_default();
                match key {
                    "enter" => {
                        let q = entry.clone();
                        self.apply_location_override(key_name.clone(), None, q, cx);
                    }
                    "backspace" => {
                        entry.pop();
                        cx.notify();
                    }
                    "space" => {
                        entry.push(' ');
                        cx.notify();
                    }
                    _ if !mods.platform && !mods.control && !mods.alt => {
                        append_printable_key(entry, event);
                        cx.notify();
                    }
                    _ => {}
                }
                cx.stop_propagation();
                return;
            }
            if self.locations.input_focused {
                match key {
                    "enter" => {
                        let q = self.locations.input.clone();
                        self.apply_location_from_current_scope(q, cx);
                    }
                    "backspace" => {
                        self.locations.input.pop();
                        cx.notify();
                    }
                    "space" => {
                        self.locations.input.push(' ');
                        cx.notify();
                    }
                    _ if !mods.platform && !mods.control && !mods.alt => {
                        append_printable_key(&mut self.locations.input, event);
                        cx.notify();
                    }
                    _ => {}
                }
                cx.stop_propagation();
                return;
            }
        }

        if self.active_view == ActiveView::HelpGuide && self.help_state.search_focused {
            match key {
                "backspace" => {
                    self.help_state.query.pop();
                    cx.notify();
                }
                "space" => {
                    self.help_state.query.push(' ');
                    cx.notify();
                }
                _ if !mods.platform && !mods.control && !mods.alt => {
                    append_printable_key(&mut self.help_state.query, event);
                    cx.notify();
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        if self.inspector.species_input_focused {
            match key {
                "enter" => {
                    self.commit_inspector_species(false, cx);
                }
                "up" => {
                    self.inspector.move_cursor(-1);
                    cx.notify();
                }
                "down" => {
                    self.inspector.move_cursor(1);
                    cx.notify();
                }
                "backspace" => {
                    let mut q = self.inspector.species_query.clone();
                    q.pop();
                    self.inspector.set_query(q, self.taxonomy.as_deref());
                    cx.notify();
                }
                "space" => {
                    let mut q = self.inspector.species_query.clone();
                    q.push(' ');
                    self.inspector.set_query(q, self.taxonomy.as_deref());
                    cx.notify();
                }
                _ if !mods.platform && !mods.control && !mods.alt => {
                    let mut q = self.inspector.species_query.clone();
                    if append_printable_key(&mut q, event) {
                        self.inspector.set_query(q, self.taxonomy.as_deref());
                        cx.notify();
                    }
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        if self.grid.search_focused {
            match key {
                "enter" => {
                    self.grid.search_focused = false;
                    cx.notify();
                }
                "backspace" => {
                    let mut q = self.grid.search_query.clone();
                    q.pop();
                    self.set_grid_search_query(q, cx);
                }
                "space" => {
                    let mut q = self.grid.search_query.clone();
                    q.push(' ');
                    self.set_grid_search_query(q, cx);
                }
                _ if !mods.platform && !mods.control && !mods.alt => {
                    let mut q = self.grid.search_query.clone();
                    if append_printable_key(&mut q, event) {
                        self.set_grid_search_query(q, cx);
                    }
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        if mods.platform && key == "z" {
            if self.active_action_sheet.is_none() && self.loupe.is_none() {
                self.undo_last_edit(cx);
            }
            cx.stop_propagation();
            return;
        }

        if mods.platform && key == "a" && self.snapshot.is_some() {
            if self.active_action_sheet.is_none() && self.loupe.is_none() {
                if let Some(snap) = self.snapshot.clone() {
                    self.grid.select_all(&snap);
                    cx.notify();
                }
            }
            cx.stop_propagation();
            return;
        }

        if !mods.platform && !mods.control && !mods.alt && key == "i" {
            if self.active_action_sheet.is_none() && self.loupe.is_none() {
                self.toggle_inspector(cx);
            }
            cx.stop_propagation();
            return;
        }

        if self.snapshot.is_some()
            && self.active_action_sheet.is_none()
            && (self.loupe.is_some()
                || matches!(
                    self.active_view,
                    ActiveView::CatalogGrid | ActiveView::NeedsReview
                ))
            && !mods.platform
            && !mods.control
            && !mods.alt
        {
            if self.loupe.is_some() {
                match key {
                    "left" | "k" => {
                        self.step_loupe(-1, cx);
                        cx.stop_propagation();
                    }
                    "right" | "j" => {
                        self.step_loupe(1, cx);
                        cx.stop_propagation();
                    }
                    "v" => {
                        self.validate_active_bundle(true, cx);
                        cx.stop_propagation();
                    }
                    "1" => {
                        self.apply_candidate_index(0, cx);
                        cx.stop_propagation();
                    }
                    "2" => {
                        self.apply_candidate_index(1, cx);
                        cx.stop_propagation();
                    }
                    "3" => {
                        self.apply_candidate_index(2, cx);
                        cx.stop_propagation();
                    }
                    "b" => {
                        self.inspector.toggle_propagate_burst();
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "c" => {
                        self.loupe = None;
                        self.focus_species_autocomplete(cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
                return;
            }

            match key {
                "left" | "k" => {
                    if let Some(snap) = self.snapshot.clone() {
                        self.grid.move_active(-1, &snap);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
                "right" | "j" => {
                    if let Some(snap) = self.snapshot.clone() {
                        self.grid.move_active(1, &snap);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
                "up" => {
                    if let Some(snap) = self.snapshot.clone() {
                        let cols = self.grid.last_columns.max(1) as isize;
                        self.grid.move_active(-cols, &snap);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
                "down" => {
                    if let Some(snap) = self.snapshot.clone() {
                        let cols = self.grid.last_columns.max(1) as isize;
                        self.grid.move_active(cols, &snap);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }
                "space" | "enter" => {
                    self.open_loupe_for_active(cx);
                    cx.stop_propagation();
                }
                "v" => {
                    self.validate_active_bundle(true, cx);
                    cx.stop_propagation();
                }
                "1" => {
                    self.apply_candidate_index(0, cx);
                    cx.stop_propagation();
                }
                "2" => {
                    self.apply_candidate_index(1, cx);
                    cx.stop_propagation();
                }
                "3" => {
                    self.apply_candidate_index(2, cx);
                    cx.stop_propagation();
                }
                "b" => {
                    self.inspector.toggle_propagate_burst();
                    cx.notify();
                    cx.stop_propagation();
                }
                "c" => {
                    self.focus_species_autocomplete(cx);
                    cx.stop_propagation();
                }
                "l" => {
                    self.set_active_view(ActiveView::Locations, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
        }
    }

    fn render_title_bar(&self, palette: &ThemePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let archive_label = self.active_archive.as_ref().map_or_else(
            || "No archive open".to_string(),
            |p| p.display().to_string(),
        );
        let mode_badge = self.active_mode_badge();
        let has_rollup = self.view_counts().has_rollup;
        let loc_label = self
            .active_location_summary()
            .map_or_else(|| "Set Location…".to_string(), |l| format!("Loc: {l}"));
        let has_archive = self.active_archive.is_some();

        div()
            .id("title-bar")
            .h(px(44.0))
            .flex_shrink_0()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3()
            .bg(palette.surface_sidebar)
            .border_b_1()
            .border_color(palette.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .flex_1()
                    .child(toolbar_icon_button(
                        "toggle-sidebar-btn",
                        if self.prefs.left_sidebar_open {
                            "Hide Sidebar"
                        } else {
                            "Sidebar"
                        },
                        palette,
                        cx.listener(|this, _ev, _window, cx| this.toggle_sidebar(cx)),
                    ))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(palette.accent)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui::rgb(0xFF_FF_FF))
                            .child("avicull"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if has_archive {
                                palette.text_primary
                            } else {
                                palette.text_muted
                            })
                            .truncate()
                            .child(archive_label),
                    )
                    .when_some(mode_badge, |el, mode| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(palette.surface_card)
                                .border_1()
                                .border_color(palette.border)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.text_secondary)
                                .child(mode),
                        )
                    })
                    .when(has_rollup, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(palette.human_badge_bg)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.human_badge)
                                .child("Rollup"),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .when(has_archive, |el| {
                        el.child(
                            div()
                                .id("header-location-pill")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(palette.surface_card)
                                .border_1()
                                .border_color(palette.border)
                                .hover(|s| s.border_color(palette.accent))
                                .cursor_pointer()
                                .max_w(px(180.0))
                                .text_xs()
                                .text_color(palette.text_primary)
                                .truncate()
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.set_active_view(ActiveView::Locations, cx);
                                }))
                                .child(loc_label),
                        )
                        .child(toolbar_icon_button(
                            "header-open-html",
                            "Open HTML ↗",
                            palette,
                            cx.listener(|this, _ev, _window, cx| this.open_html_catalog(cx)),
                        ))
                    })
                    .child(
                        div()
                            .id("header-cmd-k")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(palette.accent_subtle)
                            .border_1()
                            .border_color(palette.border)
                            .hover(|s| s.border_color(palette.accent))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.accent)
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.toggle_palette(cx);
                            }))
                            .child("⌘K Actions"),
                    )
                    .child(toolbar_icon_button(
                        "toggle-inspector-btn",
                        if self.prefs.right_inspector_open {
                            "Hide Inspector"
                        } else {
                            "Inspector"
                        },
                        palette,
                        cx.listener(|this, _ev, _window, cx| this.toggle_inspector(cx)),
                    )),
            )
    }

    fn render_error_banner(
        &self,
        message: &str,
        palette: &ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("error-banner")
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_2()
            .bg(palette.error_bg)
            .border_b_1()
            .border_color(palette.error)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.error)
                    .child(message.to_string()),
            )
            .child(
                div()
                    .id("dismiss-error-banner")
                    .flex_shrink_0()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(palette.surface_card)
                    .border_1()
                    .border_color(palette.border)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(palette.text_primary)
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.dismiss_error_banner(cx);
                    }))
                    .child("Dismiss"),
            )
    }

    fn render_empty_state(
        &self,
        palette: &ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut recent_row = div().flex().flex_row().flex_wrap().justify_center().gap_2();
        for (idx, path) in self.prefs.recent_archives.iter().enumerate().take(4) {
            let p = path.clone();
            let label = path
                .file_name()
                .and_then(|n| n.to_str())
                .map_or_else(|| path.display().to_string(), str::to_string);
            recent_row = recent_row.child(
                div()
                    .id(SharedString::from(format!("empty-recent-{idx}")))
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .bg(palette.surface_sidebar)
                    .border_1()
                    .border_color(palette.border)
                    .hover(|s| s.border_color(palette.accent))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(palette.text_primary)
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.open_archive(p.clone(), cx);
                    }))
                    .child(label),
            );
        }

        div()
            .id("empty-state-prompt")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p_6()
            .bg(palette.surface_base)
            .child(
                div()
                    .w_full()
                    .max_w(px(520.0))
                    .p_6()
                    .rounded_lg()
                    .bg(palette.surface_card)
                    .border_1()
                    .border_color(palette.border)
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(palette.accent_subtle)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.accent)
                            .child("LOCAL-FIRST · NON-DESTRUCTIVE BY DEFAULT"),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.text_primary)
                            .child(if self.is_loading_archive {
                                "Loading Archive…"
                            } else {
                                "Open an Archive Folder"
                            }),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_secondary)
                            .child(if self.is_loading_archive {
                                "Reading manifest database and preparing thumbnails. Large NFS/NAS archives may take a moment."
                            } else {
                                "Select any folder organized with avicull to review photos, apply instant corrections, and run CLI workflows with plain-English guidance."
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("empty-open-folder-cta")
                                    .px_4()
                                    .py_2()
                                    .rounded_md()
                                    .bg(palette.accent)
                                    .hover(|s| s.bg(palette.accent_hover))
                                    .cursor_pointer()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui::rgb(0xFF_FF_FF))
                                    .on_click(cx.listener(|this, _ev, _window, cx| {
                                        this.prompt_open_folder(cx);
                                    }))
                                    .child("Open Folder…"),
                            )
                            .child(
                                div()
                                    .id("empty-open-help-cta")
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .bg(palette.surface_sidebar)
                                    .border_1()
                                    .border_color(palette.border)
                                    .hover(|s| s.border_color(palette.accent))
                                    .cursor_pointer()
                                    .text_sm()
                                    .text_color(palette.text_primary)
                                    .on_click(cx.listener(|this, _ev, _window, cx| {
                                        this.set_active_view(ActiveView::HelpGuide, cx);
                                    }))
                                    .child("Help Guide"),
                            )
                            .child(
                                div()
                                    .id("empty-open-palette-cta")
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .bg(palette.surface_sidebar)
                                    .border_1()
                                    .border_color(palette.border)
                                    .hover(|s| s.border_color(palette.accent))
                                    .cursor_pointer()
                                    .text_sm()
                                    .text_color(palette.text_primary)
                                    .on_click(cx.listener(|this, _ev, _window, cx| {
                                        this.open_palette(cx);
                                    }))
                                    .child("⌘K Actions"),
                            ),
                    )
                    .when(!self.prefs.recent_archives.is_empty(), |el| {
                        el.child(
                            div()
                                .w_full()
                                .pt_3()
                                .border_t_1()
                                .border_color(palette.border)
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child("Recent archives"),
                                )
                                .child(recent_row),
                        )
                    }),
            )
    }

    /// Clean placeholder hook for Task 8 virtualized Catalog Grid.
    pub fn render_catalog_grid_placeholder(&self, palette: &ThemePalette) -> impl IntoElement {
        let count = self.view_counts().total;
        div()
            .id("catalog-grid-placeholder")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .bg(palette.surface_base)
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text_primary)
                    .child(format!("Catalog Grid · {count} bundles loaded")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(palette.text_secondary)
                    .child("Virtualized photo grid plugs in here (Task 8)."),
            )
    }

    /// Clean placeholder hook for Task 8 right collapsible Inspector pane.
    pub fn render_inspector_placeholder(&self, palette: &ThemePalette) -> impl IntoElement {
        let width = self.prefs.right_width.clamp(260.0, 310.0);
        div()
            .id("right-inspector-placeholder")
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .bg(palette.surface_sidebar)
            .border_l_1()
            .border_color(palette.border)
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text_muted)
                    .child("INSPECTOR & CURATION"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(palette.text_secondary)
                    .child("Select a photo to inspect predictions, override species, or propagate burst edits."),
            )
    }

    /// Clean placeholder hook for Tasks 8–9 secondary views.
    pub fn render_secondary_view_placeholder(
        &self,
        view: ActiveView,
        palette: &ThemePalette,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!(
                "view-placeholder-{}",
                view.slug()
            )))
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .bg(palette.surface_base)
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text_primary)
                    .child(view.label()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(palette.text_secondary)
                    .child(view.description()),
            )
    }

    /// Clean placeholder hook for Task 10 descriptor-driven Action Sheet modal.
    pub fn render_action_sheet_placeholder(
        &self,
        cmd_id: CommandId,
        palette: &ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let desc = self.commands.iter().find(|d| d.id == cmd_id);
        let title = desc.map_or(cmd_id.cli_name(), |d| d.title);
        let description = desc.map_or("Configure and run this command.", |d| d.description);
        let cli_name = desc.map_or(cmd_id.cli_name(), |d| d.cli_name);
        let backdrop = if palette.is_dark {
            rgba(0x00_00_00_88)
        } else {
            rgba(0x00_00_00_44)
        };

        div()
            .id("action-sheet-backdrop")
            .absolute()
            .inset_0()
            .bg(backdrop)
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _ev, _window, cx| this.close_action_sheet(cx)),
            )
            .child(
                div()
                    .id("action-sheet-card")
                    .w(px(520.0))
                    .p_5()
                    .rounded_lg()
                    .bg(palette.surface_elevated)
                    .border_1()
                    .border_color(palette.border_strong)
                    .flex()
                    .flex_col()
                    .gap_3()
                    .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(palette.text_primary)
                                    .child(title),
                            )
                            .child(toolbar_icon_button(
                                "action-sheet-close",
                                "Close",
                                palette,
                                cx.listener(|this, _ev, _window, cx| this.close_action_sheet(cx)),
                            )),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_secondary)
                            .child(description),
                    )
                    .child(
                        div()
                            .p_2p5()
                            .rounded_md()
                            .bg(palette.surface_sidebar)
                            .border_1()
                            .border_color(palette.border)
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child(format!(
                                "avicull {cli_name} (Action Sheet form plugs in here in Task 10)"
                            )),
                    ),
            )
    }

    /// Clean placeholder hook for Task 8–9 high-resolution Loupe overlay.
    pub fn render_loupe_placeholder(
        &self,
        loupe: &LoupeState,
        palette: &ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let backdrop = if palette.is_dark {
            rgba(0x00_00_00_CC)
        } else {
            rgba(0x1C_1C_1E_CC)
        };
        div()
            .id("loupe-overlay-placeholder")
            .absolute()
            .inset_0()
            .bg(backdrop)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(gpui::rgb(0xF5_F5_F7))
                    .child(format!("Loupe preview: {}", loupe.bundle_id)),
            )
            .child(toolbar_icon_button(
                "loupe-close-btn",
                "Close (Esc)",
                palette,
                cx.listener(|this, _ev, _window, cx| {
                    this.loupe = None;
                    cx.notify();
                }),
            ))
    }

    fn render_status_bar(
        &self,
        palette: &ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let toast_el = if self.is_loading_archive {
            div()
                .id("status-loading-archive")
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .bg(palette.accent),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.text_primary)
                        .child("Loading archive…"),
                )
                .into_any_element()
        } else if let Some(toast) = self.toasts.back() {
            let dot_color = match toast.level {
                ToastLevel::Info => palette.accent,
                ToastLevel::Success => palette.confirmed,
                ToastLevel::Warning => palette.review,
                ToastLevel::Error => palette.error,
            };
            let toast_id = toast.id;
            let text = toast.message.clone();
            let detail = toast.detail.clone();
            let copy_text = match &detail {
                Some(d) if !d.is_empty() => format!("{text}: {d}"),
                _ => text.clone(),
            };
            div()
                .id("status-toast")
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .min_w_0()
                .cursor_pointer()
                .on_click(cx.listener(move |_this, _ev, _window, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.clone()));
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .bg(dot_color),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_primary)
                        .truncate()
                        .child(text),
                )
                .when_some(detail, |el, d| {
                    el.child(
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .truncate()
                            .child(format!("· {d}")),
                    )
                })
                .child(
                    div()
                        .id("status-dismiss-toast")
                        .flex_shrink_0()
                        .px_1()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .hover(|s| s.text_color(palette.text_primary))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            cx.stop_propagation();
                            this.dismiss_toast(toast_id, cx);
                        }))
                        .child("×"),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_row()
                .items_center()
                .min_w_0()
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .truncate()
                        .child("Ready · ⌘K Commands · ⌘B Sidebar · I Inspector"),
                )
                .into_any_element()
        };

        let job_el = self.active_job.as_ref().map(|job| {
            let pct = job.total.filter(|&t| t > 0).map_or(0.35_f32, |t| {
                (job.current as f32 / t as f32).clamp(0.0, 1.0)
            });
            let bar_width = (pct * 120.0).round();
            div()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(280.0))
                        .text_xs()
                        .text_color(palette.text_secondary)
                        .truncate()
                        .child(format!("{} · {}", job.stage, job.message)),
                )
                .child(
                    div()
                        .w(px(120.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(palette.border)
                        .overflow_hidden()
                        .child(div().w(px(bar_width)).h_full().bg(palette.accent)),
                )
                .child(
                    div()
                        .id("status-cancel-job")
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .bg(palette.error_bg)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.error)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.cancel_active_job(cx);
                        }))
                        .child("Cancel"),
                )
        });

        div()
            .id("status-bar")
            .h(px(28.0))
            .flex_shrink_0()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .bg(palette.surface_sidebar)
            .border_t_1()
            .border_color(palette.border)
            .child(div().flex_1().min_w_0().child(toast_el))
            .when_some(job_el, |el, j| el.child(j))
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child(self.cache_summary_text()),
            )
    }
}

impl Render for AvicullApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let palette = ThemePalette::for_appearance(is_dark);

        let show_inspector = self.prefs.right_inspector_open
            && self.snapshot.is_some()
            && self.active_view != ActiveView::HelpGuide;
        let window_w: f32 = window.viewport_size().width.into();
        let sidebar_w = if self.prefs.left_sidebar_open {
            self.sidebar_width
        } else {
            0.0
        };
        let inspector_w = if show_inspector {
            self.prefs.right_width.clamp(260.0, 310.0)
        } else {
            0.0
        };
        let grid_width = (window_w - sidebar_w - inspector_w - 24.0).max(200.0);

        let center_content = match self.active_view {
            ActiveView::HelpGuide => render_help_view(self, &palette, cx).into_any_element(),
            ActiveView::CatalogGrid | ActiveView::NeedsReview if self.snapshot.is_none() => {
                self.render_empty_state(&palette, cx).into_any_element()
            }
            ActiveView::CatalogGrid | ActiveView::NeedsReview => {
                render_catalog_grid(self, &palette, grid_width, cx).into_any_element()
            }
            ActiveView::SpeciesTally => {
                render_species_tally_view(self, &palette, cx).into_any_element()
            }
            ActiveView::ReviewDiff => {
                render_review_diff_view(self, &palette, cx).into_any_element()
            }
            ActiveView::Locations => render_locations_view(self, &palette, cx).into_any_element(),
            ActiveView::EvictedFiles => {
                render_evicted_files_view(self, &palette, cx).into_any_element()
            }
        };

        div()
            .id("avicull-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(palette.surface_base)
            .text_color(palette.text_primary)
            .on_key_down(cx.listener(|this, event, _window, cx| {
                this.handle_key_down(event, cx);
            }))
            .child(self.render_title_bar(&palette, cx))
            .when_some(self.error_banner.clone(), |el, msg| {
                el.child(self.render_error_banner(&msg, &palette, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .when(self.prefs.left_sidebar_open, |el| {
                        el.child(render_sidebar(self, &palette, cx))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .overflow_hidden()
                            .child(center_content),
                    )
                    .when(show_inspector, |el| {
                        el.child(render_inspector(self, &palette, cx))
                    }),
            )
            .child(self.render_status_bar(&palette, cx))
            .when_some(self.loupe.clone(), |el, loupe| {
                el.child(render_loupe(self, &loupe, &palette, cx))
            })
            .when_some(self.active_action_sheet, |el, cmd_id| {
                if let (Some(sheet), Some(desc)) = (
                    self.action_sheet.as_ref(),
                    self.commands.iter().find(|d| d.id == cmd_id),
                ) {
                    el.child(render_action_sheet(sheet, desc, &palette, cx))
                } else {
                    el.child(self.render_action_sheet_placeholder(cmd_id, &palette, cx))
                }
            })
            .when(self.palette.is_open, |el| {
                el.child(render_palette_overlay(self, &palette, cx))
            })
    }
}

pub(crate) fn append_printable_key(target: &mut String, event: &KeyDownEvent) -> bool {
    if let Some(ch) = &event.keystroke.key_char {
        let clean: String = ch.chars().filter(|c| !c.is_control()).collect();
        if !clean.is_empty() {
            target.push_str(&clean);
            return true;
        }
    } else if event.keystroke.key.len() == 1 {
        target.push_str(&event.keystroke.key);
        return true;
    }
    false
}

fn collect_target_indices(
    snap: &CatalogSnapshot,
    active_row: &avicull::catalog::service::CatalogRow,
    propagate_burst: bool,
) -> Vec<usize> {
    if propagate_burst {
        if let Some(bid) = active_row.burst_id.as_deref() {
            let group = snap.burst_group(bid);
            if !group.is_empty() {
                return group;
            }
        }
    }
    snap.rows
        .iter()
        .position(|r| r.bundle_id == active_row.bundle_id)
        .into_iter()
        .collect()
}

fn snapshot_rows(
    snap: &CatalogSnapshot,
    indices: &[usize],
) -> Vec<(usize, avicull::catalog::service::CatalogRow)> {
    indices
        .iter()
        .filter_map(|&idx| snap.rows.get(idx).cloned().map(|r| (idx, r)))
        .collect()
}

fn mode_badge_label(mode: OrganizationMode) -> &'static str {
    match mode {
        OrganizationMode::InPlace => "in-place",
        OrganizationMode::InPlaceRename => "in-place-rename",
        OrganizationMode::HierarchicalHardlinkHierarchy => "hierarchy",
    }
}

fn toolbar_icon_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    palette: &ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id.into())
        .flex_shrink_0()
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(palette.surface_card)
        .border_1()
        .border_color(palette.border)
        .hover(|s| s.bg(palette.surface_card_hover))
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text_primary)
        .on_click(on_click)
        .child(label.into())
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::todo
)]
mod tests {
    use super::*;
    use crate::prefs::PrefsWriter;
    use gpui::{size, TestAppContext, VisualTestContext};

    #[gpui::test]
    fn test_prepare_for_quit_flushes_prefs_when_db_barrier_consumes_budget(
        cx: &mut TestAppContext,
    ) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let prefs_path = tmp.path().join("gui_state.json");
        let writer = PrefsWriter::spawn_flush_only_for_test(prefs_path.clone());
        let window = cx.add_window(|window, cx| {
            let app = AvicullApp::with_prefs_and_writer(
                GuiPrefs::default(),
                true,
                Some(Arc::new(writer)),
                cx,
            );
            let focus = app.focus_handle.clone();
            window.focus(&focus, cx);
            app
        });
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.update(|window, _cx| {
            window.resize(size(px(1280.0), px(820.0)));
            window.refresh();
        });

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        window
            .update(&mut vcx, |app, _window, cx| {
                app.toggle_sidebar(cx);
                assert!(!app.prefs.left_sidebar_open);
                assert!(
                    app.db_writer
                        .send(DbWriteJob::Block {
                            entered: entered_tx,
                            release: release_rx,
                        })
                        .is_ok(),
                    "queue blocking db writer job"
                );
                entered_rx
                    .recv_timeout(Duration::from_secs(2))
                    .expect("db writer entered block");
                let shutdown = app.prepare_for_quit(cx);
                shutdown.detach();
            })
            .expect("prepare quit while barrier is blocked");

        for _ in 0..12 {
            vcx.run_until_parked();
            if prefs_path.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let persisted = GuiPrefs::load_from(&prefs_path);
        assert!(
            prefs_path.exists(),
            "prefs flush must persist even when the DB barrier consumes the shutdown budget"
        );
        assert!(
            !persisted.left_sidebar_open,
            "persisted prefs must include the latest toggle"
        );
        drop(release_tx);
    }

    #[gpui::test]
    fn test_new_action_worker_keeps_previous_live_worker_tracked_for_quit(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().to_path_buf();
        let window = cx.add_window(|window, cx| {
            let app = AvicullApp::with_prefs(GuiPrefs::default(), false, cx);
            let focus = app.focus_handle.clone();
            window.focus(&focus, cx);
            app
        });
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.update(|window, _cx| {
            window.resize(size(px(1280.0), px(820.0)));
            window.refresh();
        });

        let (old_tx, old_rx) = mpsc::channel::<()>();
        let (new_tx, new_rx) = mpsc::channel::<()>();
        drop(new_tx);
        window
            .update(&mut vcx, |app, _window, cx| {
                app.action_worker_done = Some(old_rx);
                app.track_action_worker_done(new_rx);
                assert_eq!(
                    app.retired_action_worker_done.len(),
                    1,
                    "superseded live worker must remain tracked"
                );
                assert!(app.action_worker_done.is_some());
                app.html_sync.mark_dirty(root.clone());
                let shutdown = app.prepare_for_quit(cx);
                shutdown.detach();
            })
            .expect("prepare quit with retired live worker");
        for _ in 0..8 {
            vcx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !root.join("catalog.html").exists(),
            "quit must skip catalog rendering while a retired worker is still live"
        );
        drop(old_tx);
    }
}
