//! Descriptor-driven CLI action sheets for all 14 active non-help `avicull` commands
//! (the 15th active command, `help`, routes to the Help Guide).
//!
//! Every form, default value, help string, safety badge, and shell-quoted CLI preview is derived
//! directly from [`avicull::cli_descriptors`]. Zero CLI flag schemas are duplicated here, and
//! [`CommandId::Update`] is strictly check-only (`#116`).

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use avicull::catalog::service::CatalogSnapshot;
use avicull::cli::{
    ArchiveIoArgs, CleanArgs, Commands, CompactPreviewsArgs, CorrectArgs, CreateMockDatasetArgs,
    HelpArgs, LocationArgs, ModelsArgs, OrganizationMode, OrganizeAllArgs, OrganizeArgs,
    ReclassifyArgs, ReclassifyMode, RelinkArgs, RenderCatalogArgs, ReportArgs, ScanArgs,
    SharedOrganizeOptions, UpdateArgs,
};
use avicull::cli_descriptors::{
    format_cli_preview, CommandDescriptor, CommandId, FieldDescriptor, FieldKind, SafetyBadge,
    DEFERRED_SUBCOMMANDS,
};
use avicull::db::RunSummary;
use avicull::types::CancelToken;
use avicull::update::UpdateCheckResult;
use gpui::{
    div, prelude::*, px, rgb, rgba, ClipboardItem, Context, FontWeight, KeyDownEvent, MouseButton,
    ScrollHandle, SharedString,
};

use crate::app::{append_printable_key, AvicullApp};
use crate::theme::ThemePalette;

/// Maximum number of log lines retained inside the action sheet ring buffer.
pub const MAX_LOG_LINES: usize = 200;

/// GitHub Releases URL linked from the check-only Update sheet (`#116`).
pub const GITHUB_RELEASES_URL: &str = "https://github.com/sharmask7777/avicull/releases/latest";

/// Field keys placed inside the collapsible `Advanced thresholds & runtime` drawer when not required.
const ADVANCED_FIELD_KEYS: &[&str] = &[
    "min_confidence",
    "min_detect",
    "burst_window_ms",
    "confidence_mode",
    "geo_prior_weight",
    "max_cache_size",
    "locations_file",
    "default_lat",
    "default_lon",
    "models_dir",
    "threads",
    "no_prompt",
    "verbose",
    "update_region_cache",
    "db",
];

/// Returns `true` when `field` belongs under the collapsible advanced drawer.
#[must_use]
pub fn is_advanced_field(field: &FieldDescriptor) -> bool {
    !field.required && ADVANCED_FIELD_KEYS.contains(&field.key.as_str())
}

/// Returns `true` when completing `id` can mutate archive manifests, previews, or disk links.
#[must_use]
pub const fn command_mutates_archive(id: CommandId) -> bool {
    matches!(
        id,
        CommandId::Organize
            | CommandId::OrganizeAll
            | CommandId::Reclassify
            | CommandId::RenderCatalog
            | CommandId::Correct
            | CommandId::Location
            | CommandId::Relink
            | CommandId::Clean
            | CommandId::CompactPreviews
    )
}

/// Returns `true` when the active archive should be reloaded after `id` succeeds with `values`.
#[must_use]
pub fn should_reload_after_command(id: CommandId, values: &BTreeMap<String, String>) -> bool {
    if !command_mutates_archive(id) {
        return false;
    }
    let dry_run = values.get("dry_run").is_some_and(|v| v == "true");
    !(dry_run && matches!(id, CommandId::Organize | CommandId::CompactPreviews))
}

/// Returns `true` when a running invocation of `id` honors cooperative cancellation.
#[must_use]
pub const fn command_supports_cancellation(id: CommandId) -> bool {
    !matches!(id, CommandId::CreateMockDataset | CommandId::Help)
}

/// Maps a command descriptor and its current form values to a plain-English safety badge label.
#[must_use]
pub fn safety_badge_label(
    desc: &CommandDescriptor,
    values: &BTreeMap<String, String>,
) -> &'static str {
    if desc.id == CommandId::Update {
        return "Network";
    }
    if desc.id == CommandId::Models && values.get("action").is_some_and(|a| a == "update") {
        return "Network";
    }
    if values
        .get("reclassify_mode")
        .is_some_and(|m| m == "forced-all")
    {
        return "Overwrites Edits";
    }
    if let Some(mode) = values.get("mode") {
        if mode == "in-place-rename" {
            return "Modifies Filenames";
        }
        if mode == "hierarchy" {
            return "Hard Links";
        }
    }
    match desc.safety {
        SafetyBadge::ReadOnly => "Read-Only",
        SafetyBadge::CatalogOnly => "Safe Default",
        SafetyBadge::Reversible => "Safe Default",
    }
}

/// Latest structured progress snapshot displayed inside the running action sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionProgress {
    /// Pipeline stage identifier.
    pub stage: String,
    /// Completed items in the current stage.
    pub current: usize,
    /// Optional total item count.
    pub total: Option<usize>,
    /// Human-readable status line.
    pub message: String,
}

/// Sortable column options for the native `report` table view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportSortColumn {
    Species,
    Count,
    MeanConfidence,
}

/// Aggregated species row rendered in the native `report` table.
#[derive(Debug, Clone, PartialEq)]
pub struct ReportTableRow {
    /// Species folder slug.
    pub species: String,
    /// Bundle count for this species.
    pub count: usize,
    /// Mean final confidence across bundles in `[0.0, 1.0]`.
    pub mean_confidence: f32,
}

/// Interactive state for the active descriptor-driven CLI action sheet modal.
#[derive(Debug, Clone)]
pub struct ActionSheetState {
    /// Active CLI subcommand identifier.
    pub command_id: CommandId,
    /// Form field values keyed by [`FieldDescriptor::key`].
    pub values: BTreeMap<String, String>,
    /// Whether the collapsible advanced thresholds/runtime section is expanded.
    pub advanced_expanded: bool,
    /// Field key currently capturing keyboard text input, if any.
    pub focused_field: Option<String>,
    /// Shell-quoted equivalent CLI command preview kept synchronized with `values`.
    pub cli_preview: String,
    /// Recorded pipeline runs available for `relink` / `clean` / `report` pickers.
    pub run_options: Vec<RunSummary>,
    /// Whether `clean` is waiting for the user's explicit rollback confirmation click.
    pub clean_confirm_pending: bool,
    /// Whether a background execution is currently running.
    pub running: bool,
    /// Whether the active command honors cooperative cancellation at safe points.
    pub cancellable: bool,
    /// Latest progress event emitted by the running command.
    pub progress: Option<ActionProgress>,
    /// Bounded ring buffer of progress and status log lines.
    pub log_lines: VecDeque<String>,
    /// Final success summary or error message from the last run.
    pub last_result: Option<std::result::Result<String, String>>,
    /// Cooperative cancellation handle for the running command.
    pub cancel: Option<CancelToken>,
    /// Native aggregated rows populated by `CommandId::Report`.
    pub report_rows: Vec<ReportTableRow>,
    /// Active sort column for `report_rows`.
    pub report_sort_col: ReportSortColumn,
    /// Sort direction for `report_rows`.
    pub report_sort_asc: bool,
    /// Raw JSON/CSV/table output produced by `CommandId::Report`.
    pub report_raw_preview: Option<Arc<String>>,
    /// Native status readout returned by `render_models_status` for `CommandId::Models`.
    pub models_status: Option<String>,
    /// Read-only release check payload for `CommandId::Update` (`#116`).
    pub update_check: Option<UpdateCheckResult>,
    /// Scroll handle for the sheet body.
    pub body_scroll: ScrollHandle,
}

impl ActionSheetState {
    /// Initializes a new action sheet populated with clap-derived defaults and optional archive context.
    #[must_use]
    pub fn new(
        desc: &CommandDescriptor,
        active_archive: Option<&Path>,
        snapshot: Option<&CatalogSnapshot>,
    ) -> Self {
        let values = default_values_for(desc, active_archive);
        let run_options = snapshot.map_or_else(Vec::new, |s| s.runs.clone());
        let mut state = Self {
            command_id: desc.id,
            values,
            advanced_expanded: false,
            focused_field: None,
            cli_preview: String::new(),
            run_options,
            clean_confirm_pending: false,
            running: false,
            cancellable: command_supports_cancellation(desc.id),
            progress: None,
            log_lines: VecDeque::new(),
            last_result: None,
            cancel: None,
            report_rows: Vec::new(),
            report_sort_col: ReportSortColumn::Count,
            report_sort_asc: false,
            report_raw_preview: None,
            models_status: None,
            update_check: None,
            body_scroll: ScrollHandle::new(),
        };
        if state.command_id == CommandId::Clean
            || state.command_id == CommandId::Relink
            || state.command_id == CommandId::Report
        {
            if let Some(latest) = state.run_options.first() {
                state
                    .values
                    .entry("run_id".to_string())
                    .or_insert_with(|| latest.run_id.clone());
            }
        }
        state.refresh_preview();
        state
    }

    /// Recomputes `cli_preview` from `avicull::cli_descriptors::format_cli_preview`.
    pub fn refresh_preview(&mut self) {
        self.cli_preview = format_cli_preview(self.command_id, &self.values);
    }

    /// Sets a single field value and updates the CLI preview.
    pub fn set_field(&mut self, key: &str, value: impl Into<String>, desc: &CommandDescriptor) {
        let val = value.into();
        if desc.check_only && key == "check" {
            self.values.insert("check".to_string(), "true".to_string());
        } else if key == "no_prompt" {
            self.values
                .insert("no_prompt".to_string(), "true".to_string());
        } else if val.is_empty() {
            self.values.remove(key);
        } else {
            self.values.insert(key.to_string(), val);
        }
        if self.command_id == CommandId::Clean {
            self.clean_confirm_pending = false;
        }
        self.refresh_preview();
    }

    /// Toggles a boolean flag value and updates the CLI preview.
    pub fn toggle_bool(&mut self, key: &str, desc: &CommandDescriptor) {
        if desc.check_only && key == "check" {
            return;
        }
        if key == "no_prompt" {
            self.values
                .insert("no_prompt".to_string(), "true".to_string());
            self.refresh_preview();
            return;
        }
        let next = !is_truthy(self.values.get(key).map_or("", String::as_str));
        self.values.insert(
            key.to_string(),
            if next { "true" } else { "false" }.to_string(),
        );
        if self.command_id == CommandId::Clean {
            self.clean_confirm_pending = false;
        }
        self.refresh_preview();
    }

    /// Selects an organization mode card (`in-place`, `in-place-rename`, or `hierarchy`).
    pub fn set_organization_mode(&mut self, mode: &str, desc: &CommandDescriptor) {
        self.set_field("mode", mode, desc);
    }

    /// Selects a reclassify card (`incremental`, `fast`, `forced`, or `forced-all`).
    pub fn set_reclassify_card(&mut self, card: &str, desc: &CommandDescriptor) {
        match card {
            "incremental" => {
                self.set_field("reclassify", "false", desc);
                self.set_field("reclassify_mode", "fast", desc);
            }
            "fast" | "forced" | "forced-all" => {
                self.set_field("reclassify", "true", desc);
                self.set_field("reclassify_mode", card, desc);
            }
            _ => {}
        }
    }

    /// Resets all form values back to their `clap`-derived defaults.
    pub fn reset_defaults(&mut self, desc: &CommandDescriptor, default_input: Option<&Path>) {
        self.values = default_values_for(desc, default_input);
        self.clean_confirm_pending = false;
        self.focused_field = None;
        self.refresh_preview();
    }

    /// Appends a line to the bounded ring-buffer log drawer.
    pub fn push_log(&mut self, line: impl Into<String>) {
        if self.log_lines.len() >= MAX_LOG_LINES {
            self.log_lines.pop_front();
        }
        self.log_lines.push_back(line.into());
    }

    /// Signals cooperative cancellation if a cancellable command is currently executing.
    pub fn request_cancel(&mut self) {
        if !self.cancellable {
            self.push_log("Cannot cancel this command once started.");
            return;
        }
        match &self.cancel {
            Some(token) => {
                token.cancel();
                self.push_log("Cancellation requested…");
            }
            None => self.push_log("Cannot cancel: no active cancellable job."),
        }
    }

    /// Sorts `report_rows` by `column`, toggling direction when clicking the active column.
    pub fn set_report_sort(&mut self, column: ReportSortColumn) {
        if self.report_sort_col == column {
            self.report_sort_asc = !self.report_sort_asc;
        } else {
            self.report_sort_col = column;
            self.report_sort_asc = matches!(column, ReportSortColumn::Species);
        }
        sort_report_rows(
            &mut self.report_rows,
            self.report_sort_col,
            self.report_sort_asc,
        );
    }

    /// Handles keyboard input while a text field in the sheet is focused.
    pub fn handle_key_event(&mut self, event: &KeyDownEvent, desc: &CommandDescriptor) -> bool {
        let Some(field_key) = self.focused_field.clone() else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let mut current = self.values.get(&field_key).cloned().unwrap_or_default();
        match key {
            "backspace" => {
                current.pop();
                self.set_field(&field_key, current, desc);
                true
            }
            "space" => {
                current.push(' ');
                self.set_field(&field_key, current, desc);
                true
            }
            "enter" => {
                self.focused_field = None;
                true
            }
            _ if !mods.platform && !mods.control && !mods.alt => {
                let before = current.len();
                append_printable_key(&mut current, event);
                if current.len() != before {
                    self.set_field(&field_key, current, desc);
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Returns the currently selected `RunSummary` matching the `run_id` field, if any.
    #[must_use]
    pub fn selected_run_summary(&self) -> Option<&RunSummary> {
        let target = self.values.get("run_id").map(String::as_str);
        match target {
            Some(id) if !id.is_empty() => self.run_options.iter().find(|r| r.run_id == id),
            _ => self.run_options.first(),
        }
    }
}

fn default_values_for(
    desc: &CommandDescriptor,
    active_archive: Option<&Path>,
) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    for field in &desc.fields {
        if let Some(default) = &field.default_value {
            if field.kind == FieldKind::Bool && !is_truthy(default) {
                continue;
            }
            values.insert(field.key.clone(), default.clone());
        }
    }
    if let Some(root) = active_archive {
        let root_str = root.to_string_lossy().to_string();
        if desc.fields.iter().any(|f| f.key == "input") {
            values.insert("input".to_string(), root_str.clone());
        }
        if desc.fields.iter().any(|f| f.key == "source") && !values.contains_key("source") {
            values.insert("source".to_string(), root_str);
        }
    }
    if desc.check_only {
        values.insert("check".to_string(), "true".to_string());
    }
    if desc.fields.iter().any(|f| f.key == "no_prompt") {
        values.insert("no_prompt".to_string(), "true".to_string());
    }
    values
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "on"
    )
}

fn parse_bool(values: &BTreeMap<String, String>, key: &str) -> bool {
    values.get(key).is_some_and(|v| is_truthy(v))
}

fn parse_path(values: &BTreeMap<String, String>, key: &str) -> Option<PathBuf> {
    values
        .get(key)
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

fn parse_string(values: &BTreeMap<String, String>, key: &str) -> Option<String> {
    values
        .get(key)
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_f32(values: &BTreeMap<String, String>, key: &str, default: f32) -> Result<f32> {
    match values.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => Ok(default),
        Some(raw) => raw
            .parse::<f32>()
            .map_err(|_| anyhow!("Invalid number for '{key}': '{raw}'")),
    }
}

fn parse_f64(values: &BTreeMap<String, String>, key: &str) -> Result<Option<f64>> {
    match values.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(raw) => raw
            .parse::<f64>()
            .map(Some)
            .map_err(|_| anyhow!("Invalid number for '{key}': '{raw}'")),
    }
}

fn parse_i64(values: &BTreeMap<String, String>, key: &str, default: i64) -> Result<i64> {
    match values.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => Ok(default),
        Some(raw) => raw
            .parse::<i64>()
            .map_err(|_| anyhow!("Invalid integer for '{key}': '{raw}'")),
    }
}

fn parse_usize(values: &BTreeMap<String, String>, key: &str) -> Result<Option<usize>> {
    match values.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(raw) => raw
            .parse::<usize>()
            .map(Some)
            .map_err(|_| anyhow!("Invalid non-negative integer for '{key}': '{raw}'")),
    }
}

fn parse_org_mode(values: &BTreeMap<String, String>) -> Option<OrganizationMode> {
    match values.get("mode").map(String::as_str) {
        Some("in-place") => Some(OrganizationMode::InPlace),
        Some("in-place-rename") => Some(OrganizationMode::InPlaceRename),
        Some("hierarchy") => Some(OrganizationMode::HierarchicalHardlinkHierarchy),
        _ => None,
    }
}

fn parse_reclassify_mode(values: &BTreeMap<String, String>) -> ReclassifyMode {
    match values.get("reclassify_mode").map(String::as_str) {
        Some("forced") => ReclassifyMode::Forced,
        Some("forced-all") => ReclassifyMode::ForcedAll,
        _ => ReclassifyMode::Fast,
    }
}

fn build_archive_io(values: &BTreeMap<String, String>) -> ArchiveIoArgs {
    ArchiveIoArgs {
        input: parse_path(values, "input"),
        output: parse_path(values, "output"),
        db: parse_path(values, "db"),
    }
}

fn build_shared_options(values: &BTreeMap<String, String>) -> Result<SharedOrganizeOptions> {
    Ok(SharedOrganizeOptions {
        reclassify_mode: parse_reclassify_mode(values),
        min_confidence: parse_f32(values, "min_confidence", 0.65)?,
        min_detect: parse_f32(values, "min_detect", 0.25)?,
        locations_file: parse_path(values, "locations_file"),
        default_lat: parse_f64(values, "default_lat")?,
        default_lon: parse_f64(values, "default_lon")?,
        models_dir: parse_path(values, "models_dir"),
        threads: parse_usize(values, "threads")?,
        no_prompt: true,
        verbose: parse_bool(values, "verbose"),
        update_region_cache: parse_bool(values, "update_region_cache"),
    })
}

/// Builds a typed [`Commands`] invocation directly from `avicull::cli` structs without `clap`.
///
/// For [`CommandId::Update`], `check` is unconditionally forced to `true` (`#116`) so the desktop
/// app can never trigger self-replacement.
///
/// # Errors
/// Returns an error when a required path or text field is missing, or when a numeric field fails to parse.
pub fn build_cli_command(id: CommandId, values: &BTreeMap<String, String>) -> Result<Commands> {
    let cmd = match id {
        CommandId::Scan => Commands::Scan(ScanArgs {
            input: parse_path(values, "input")
                .ok_or_else(|| anyhow!("Scan requires an --input directory"))?,
            output: parse_path(values, "output"),
            locations_file: parse_path(values, "locations_file"),
            default_lat: parse_f64(values, "default_lat")?,
            default_lon: parse_f64(values, "default_lon")?,
            verbose: parse_bool(values, "verbose"),
        }),
        CommandId::Organize => Commands::Organize(OrganizeArgs {
            input: parse_path(values, "input")
                .ok_or_else(|| anyhow!("Organize requires an --input directory"))?,
            output: parse_path(values, "output"),
            dry_run: parse_bool(values, "dry_run"),
            force: parse_bool(values, "force"),
            reclassify: parse_bool(values, "reclassify"),
            view_only: parse_bool(values, "view_only"),
            burst_window_ms: parse_i64(values, "burst_window_ms", 3000)?,
            confidence_mode: parse_string(values, "confidence_mode")
                .unwrap_or_else(|| "burst-consensus".to_string()),
            mode: parse_org_mode(values).unwrap_or(OrganizationMode::InPlace),
            geo_prior_weight: parse_f32(values, "geo_prior_weight", 1.0)?,
            location: parse_string(values, "location"),
            max_cache_size: parse_string(values, "max_cache_size")
                .unwrap_or_else(|| "5GB".to_string()),
            shared: build_shared_options(values)?,
        }),
        CommandId::OrganizeAll => Commands::OrganizeAll(OrganizeAllArgs {
            input: parse_path(values, "input").unwrap_or_else(|| PathBuf::from(".")),
            output: parse_path(values, "output"),
            no_parent_catalog: parse_bool(values, "no_parent_catalog"),
            mode: parse_org_mode(values).unwrap_or(OrganizationMode::InPlace),
            force: parse_bool(values, "force"),
            view_only: parse_bool(values, "view_only"),
            shared: build_shared_options(values)?,
        }),
        CommandId::Reclassify => Commands::Reclassify(ReclassifyArgs {
            input: parse_path(values, "input").unwrap_or_else(|| PathBuf::from(".")),
            output: parse_path(values, "output"),
            burst_window_ms: parse_i64(values, "burst_window_ms", 3000)?,
            confidence_mode: parse_string(values, "confidence_mode")
                .unwrap_or_else(|| "burst-consensus".to_string()),
            mode: parse_org_mode(values),
            db: parse_path(values, "db"),
            geo_prior_weight: parse_f32(values, "geo_prior_weight", 1.0)?,
            location: parse_string(values, "location"),
            shared: build_shared_options(values)?,
        }),
        CommandId::RenderCatalog => Commands::RenderCatalog(RenderCatalogArgs {
            input: parse_path(values, "input").unwrap_or_else(|| PathBuf::from(".")),
            output_file: parse_path(values, "output_file"),
            trip_name: parse_string(values, "trip_name"),
            mode: parse_org_mode(values),
            no_thumbnails: parse_bool(values, "no_thumbnails"),
        }),
        CommandId::Correct => Commands::Correct(CorrectArgs {
            io: build_archive_io(values),
            file: parse_string(values, "file")
                .ok_or_else(|| anyhow!("Correct requires a --file bundle target"))?,
            species: parse_string(values, "species").unwrap_or_default(),
            category: parse_string(values, "category").unwrap_or_else(|| "Bird".to_string()),
            mode: parse_org_mode(values),
            propagate_burst: parse_bool(values, "propagate_burst"),
            validate: parse_bool(values, "validate"),
            no_prompt: true,
        }),
        CommandId::Location => Commands::Location(LocationArgs {
            io: build_archive_io(values),
            dir: parse_string(values, "dir"),
            file: parse_string(values, "file"),
            location: parse_string(values, "location")
                .ok_or_else(|| anyhow!("Location requires a --location name or coordinates"))?,
            reclassify: parse_bool(values, "reclassify"),
        }),
        CommandId::Relink => Commands::Relink(RelinkArgs {
            io: build_archive_io(values),
            min_confidence: parse_f32(values, "min_confidence", 0.65)?,
            run_id: parse_string(values, "run_id"),
            verbose: parse_bool(values, "verbose"),
        }),
        CommandId::Clean => Commands::Clean(CleanArgs {
            io: build_archive_io(values),
            run_id: parse_string(values, "run_id"),
            verbose: parse_bool(values, "verbose"),
        }),
        CommandId::Report => Commands::Report(ReportArgs {
            io: build_archive_io(values),
            run_id: parse_string(values, "run_id"),
            format: parse_string(values, "format").unwrap_or_else(|| "json".to_string()),
        }),
        CommandId::CompactPreviews => Commands::CompactPreviews(CompactPreviewsArgs {
            input: parse_path(values, "input").unwrap_or_else(|| PathBuf::from(".")),
            dry_run: parse_bool(values, "dry_run"),
        }),
        CommandId::Models => Commands::Models(ModelsArgs {
            action: parse_string(values, "action").unwrap_or_else(|| "status".to_string()),
            cache_dir: parse_path(values, "cache_dir"),
        }),
        CommandId::Update => Commands::Update(UpdateArgs { check: true }),
        CommandId::CreateMockDataset => Commands::CreateMockDataset(CreateMockDatasetArgs {
            source: parse_path(values, "source")
                .ok_or_else(|| anyhow!("Create Mock Dataset requires a --source directory"))?,
            target: parse_path(values, "target"),
            force: parse_bool(values, "force"),
        }),
        CommandId::Help => Commands::Help(HelpArgs {
            topic: parse_string(values, "topic"),
        }),
    };
    Ok(cmd)
}

/// Sorts aggregated report rows deterministically.
pub fn sort_report_rows(rows: &mut [ReportTableRow], col: ReportSortColumn, asc: bool) {
    rows.sort_by(|a, b| {
        let ord = match col {
            ReportSortColumn::Species => a.species.cmp(&b.species),
            ReportSortColumn::Count => a.count.cmp(&b.count),
            ReportSortColumn::MeanConfidence => a
                .mean_confidence
                .partial_cmp(&b.mean_confidence)
                .unwrap_or(std::cmp::Ordering::Equal),
        };
        if asc {
            ord
        } else {
            ord.reverse()
        }
    });
}

fn badge_colors(label: &str, palette: &ThemePalette) -> (gpui::Hsla, gpui::Hsla) {
    match label {
        "Read-Only" | "Safe Default" => {
            if palette.is_dark {
                (rgba(0x2F_6F_44_44).into(), rgb(0x74_D6_94).into())
            } else {
                (rgba(0x1E_8E_3E_22).into(), rgb(0x13_73_33).into())
            }
        }
        "Hard Links" | "Network" => {
            if palette.is_dark {
                (rgba(0x2F_6B_DF_44).into(), rgb(0x7D_B4_FF).into())
            } else {
                (rgba(0x1A_73_E8_22).into(), rgb(0x15_57_B0).into())
            }
        }
        "Modifies Filenames" | "Overwrites Edits" => {
            if palette.is_dark {
                (rgba(0xD9_77_06_44).into(), rgb(0xFB_BF_24).into())
            } else {
                (rgba(0xD9_77_06_22).into(), rgb(0x92_40_0E).into())
            }
        }
        _ => (palette.surface_sidebar, palette.text_secondary),
    }
}

/// Renders the descriptor-driven Action Sheet modal for `sheet`.
pub fn render_action_sheet(
    sheet: &ActionSheetState,
    desc: &CommandDescriptor,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let backdrop = if palette.is_dark {
        rgba(0x00_00_00_99)
    } else {
        rgba(0x00_00_00_4A)
    };
    let badge_label = safety_badge_label(desc, &sheet.values);
    let (badge_bg, badge_fg) = badge_colors(badge_label, palette);
    let desc_for_reset = desc.clone();

    let (common_fields, advanced_fields): (Vec<&FieldDescriptor>, Vec<&FieldDescriptor>) = desc
        .fields
        .iter()
        .partition(|field| !is_advanced_field(field));

    let has_mode = desc.fields.iter().any(|f| f.key == "mode");
    let has_reclassify = desc.fields.iter().any(|f| f.key == "reclassify_mode");
    let deferred_note = DEFERRED_SUBCOMMANDS
        .iter()
        .map(|(name, issue)| format!("{name} ({issue})"))
        .collect::<Vec<_>>()
        .join(", ");

    let run_label = if sheet.running {
        "Running…"
    } else if sheet.command_id == CommandId::Clean && sheet.clean_confirm_pending {
        "Confirm Rollback"
    } else if sheet.command_id == CommandId::Update {
        "Check for Updates"
    } else if sheet.command_id == CommandId::Models {
        match sheet.values.get("action").map(String::as_str) {
            Some("update") => "Update Models",
            _ => "Refresh Status",
        }
    } else {
        "Run"
    };

    div()
        .id("action-sheet-backdrop")
        .absolute()
        .inset_0()
        .bg(backdrop)
        .flex()
        .items_center()
        .justify_center()
        .p_5()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _ev, _window, cx| this.close_action_sheet(cx)),
        )
        .child(
            div()
                .id("action-sheet-card")
                .w(px(720.0))
                .max_h(px(680.0))
                .rounded_lg()
                .bg(palette.surface_elevated)
                .border_1()
                .border_color(palette.border_strong)
                .flex()
                .flex_col()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _ev, _window, cx| {
                        if let Some(s) = this.action_sheet.as_mut() {
                            s.focused_field = None;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                // Header
                .child(
                    div()
                        .flex_shrink_0()
                        .px_5()
                        .py_3p5()
                        .border_b_1()
                        .border_color(palette.border)
                        .flex()
                        .flex_row()
                        .items_start()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_base()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(palette.text_primary)
                                                .child(desc.title),
                                        )
                                        .child(
                                            div()
                                                .px_2()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(badge_bg)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(badge_fg)
                                                .child(badge_label),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_secondary)
                                        .child(desc.description),
                                ),
                        )
                        .child(action_button(
                            "action-sheet-close",
                            "Close",
                            palette,
                            false,
                            cx.listener(|this, _ev, _window, cx| this.close_action_sheet(cx)),
                        )),
                )
                // Scrollable Body
                .child(
                    div()
                        .id("action-sheet-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&sheet.body_scroll)
                        .px_5()
                        .py_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .when(has_mode, |el| {
                            el.child(render_mode_cards(sheet, desc, palette, cx))
                        })
                        .when(has_reclassify, |el| {
                            el.child(render_reclassify_cards(sheet, desc, palette, cx))
                        })
                        .when(
                            matches!(
                                sheet.command_id,
                                CommandId::Relink | CommandId::Clean | CommandId::Report
                            ) && !sheet.run_options.is_empty(),
                            |el| el.child(render_run_picker(sheet, desc, palette, cx)),
                        )
                        .when(
                            sheet.command_id == CommandId::Clean && sheet.clean_confirm_pending,
                            |el| el.child(render_clean_confirmation(sheet, palette, cx)),
                        )
                        .when(sheet.command_id == CommandId::Models, |el| {
                            el.child(render_models_panel(sheet, palette, cx))
                        })
                        .when(sheet.command_id == CommandId::Update, |el| {
                            el.child(render_update_panel(sheet, palette, cx))
                        })
                        .when(
                            sheet.command_id == CommandId::Report && !sheet.report_rows.is_empty(),
                            |el| el.child(render_report_panel(sheet, palette, cx)),
                        )
                        .children(
                            common_fields
                                .into_iter()
                                .filter(|f| {
                                    f.key != "mode"
                                        && f.key != "reclassify_mode"
                                        && !(matches!(
                                            sheet.command_id,
                                            CommandId::Relink
                                                | CommandId::Clean
                                                | CommandId::Report
                                        ) && f.key == "run_id"
                                            && !sheet.run_options.is_empty())
                                })
                                .map(|field| render_field_row(sheet, field, desc, palette, cx)),
                        )
                        .when(!advanced_fields.is_empty(), |el| {
                            let label = if sheet.advanced_expanded {
                                "▾ Advanced thresholds & runtime"
                            } else {
                                "▸ Advanced thresholds & runtime"
                            };
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("action-sheet-advanced-toggle")
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(palette.accent)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _ev, _window, cx| {
                                                    if let Some(s) = this.action_sheet.as_mut() {
                                                        s.advanced_expanded = !s.advanced_expanded;
                                                    }
                                                    cx.notify();
                                                }),
                                            )
                                            .child(label),
                                    )
                                    .when(sheet.advanced_expanded, |inner| {
                                        inner.child(
                                            div()
                                                .pl_3()
                                                .border_l_2()
                                                .border_color(palette.border)
                                                .flex()
                                                .flex_col()
                                                .gap_2()
                                                .children(advanced_fields.into_iter().map(
                                                    |field| {
                                                        render_field_row(
                                                            sheet, field, desc, palette, cx,
                                                        )
                                                    },
                                                )),
                                        )
                                    }),
                            )
                        })
                        // Equivalent CLI Command Preview
                        .child(render_cli_preview(sheet, palette, cx))
                        // Progress + Log Drawer
                        .when(
                            sheet.running
                                || sheet.progress.is_some()
                                || !sheet.log_lines.is_empty()
                                || sheet.last_result.is_some(),
                            |el| el.child(render_progress_and_logs(sheet, palette)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(format!("Not yet available in the app: {deferred_note}")),
                        ),
                )
                // Footer Actions
                .child(
                    div()
                        .flex_shrink_0()
                        .px_5()
                        .py_3()
                        .border_t_1()
                        .border_color(palette.border)
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(action_button(
                            "action-sheet-reset",
                            "Reset Defaults",
                            palette,
                            false,
                            cx.listener(move |this, _ev, _window, cx| {
                                let archive = this.active_archive.clone();
                                if let Some(s) = this.action_sheet.as_mut() {
                                    s.reset_defaults(&desc_for_reset, archive.as_deref());
                                }
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .when(sheet.running && sheet.cancel.is_some(), |el| {
                                    el.child(action_button(
                                        "action-sheet-cancel",
                                        "Cancel",
                                        palette,
                                        false,
                                        cx.listener(|this, _ev, _window, cx| {
                                            if let Some(s) = this.action_sheet.as_mut() {
                                                s.request_cancel();
                                            }
                                            cx.notify();
                                        }),
                                    ))
                                })
                                .child(run_action_button(
                                    "action-sheet-run",
                                    run_label,
                                    palette,
                                    sheet.running,
                                    cx.listener(|this, _ev, _window, cx| {
                                        if this.action_sheet.as_ref().is_some_and(|s| s.running) {
                                            return;
                                        }
                                        this.run_active_action_sheet(cx);
                                    }),
                                )),
                        ),
                ),
        )
}

fn render_mode_cards(
    sheet: &ActionSheetState,
    desc: &CommandDescriptor,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let active = sheet.values.get("mode").map_or("in-place", String::as_str);
    let cards = [
        ("in-place", "In-Place", "Read-only source photos"),
        ("in-place-rename", "In-Place Rename", "Journaled renames"),
        ("hierarchy", "Hierarchy", "Zero-byte hard links"),
    ];
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text_secondary)
                .child("Organization Mode"),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .children(cards.into_iter().map(|(value, title, subtitle)| {
                    let is_active = active == value;
                    let desc_c = desc.clone();
                    div()
                        .id(SharedString::from(format!("mode-card-{value}")))
                        .flex_1()
                        .p_2()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(if is_active {
                            palette.surface_selected
                        } else {
                            palette.surface_sidebar
                        })
                        .when(!is_active, |el| {
                            el.hover(|s| s.bg(palette.surface_card_hover))
                        })
                        .border_1()
                        .border_color(if is_active {
                            palette.accent
                        } else {
                            palette.border
                        })
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _ev, _window, cx| {
                                if let Some(s) = this.action_sheet.as_mut() {
                                    s.set_organization_mode(value, &desc_c);
                                }
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text_primary)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(subtitle),
                        )
                })),
        )
}

fn render_reclassify_cards(
    sheet: &ActionSheetState,
    desc: &CommandDescriptor,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let reclassify_on = parse_bool(&sheet.values, "reclassify");
    let active = if sheet.command_id == CommandId::Organize && !reclassify_on {
        "incremental"
    } else {
        sheet
            .values
            .get("reclassify_mode")
            .map_or("fast", String::as_str)
    };
    let cards = [
        ("incremental", "Incremental", "Skip cached bundles"),
        ("fast", "Fast", "Re-score embeddings"),
        ("forced", "Forced", "Re-run ML, keep edits"),
        ("forced-all", "Forced-All", "Overwrites human edits"),
    ];
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text_secondary)
                .child("Classification Mode"),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .children(cards.into_iter().map(|(value, title, subtitle)| {
                    let is_active = active == value;
                    let desc_c = desc.clone();
                    div()
                        .id(SharedString::from(format!("reclassify-card-{value}")))
                        .flex_1()
                        .p_2()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(if is_active {
                            palette.surface_selected
                        } else {
                            palette.surface_sidebar
                        })
                        .when(!is_active, |el| {
                            el.hover(|s| s.bg(palette.surface_card_hover))
                        })
                        .border_1()
                        .border_color(if is_active {
                            palette.accent
                        } else {
                            palette.border
                        })
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _ev, _window, cx| {
                                if let Some(s) = this.action_sheet.as_mut() {
                                    s.set_reclassify_card(value, &desc_c);
                                }
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text_primary)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(subtitle),
                        )
                })),
        )
}

fn render_run_picker(
    sheet: &ActionSheetState,
    desc: &CommandDescriptor,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let selected = sheet.values.get("run_id").map(String::as_str);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text_secondary)
                .child("Recorded Run"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(sheet.run_options.iter().map(|run| {
                    let is_active = selected == Some(run.run_id.as_str());
                    let rid = run.run_id.clone();
                    let desc_c = desc.clone();
                    div()
                        .id(SharedString::from(format!("run-option-{}", run.run_id)))
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(if is_active {
                            palette.surface_selected
                        } else {
                            palette.surface_sidebar
                        })
                        .border_1()
                        .border_color(if is_active {
                            palette.accent
                        } else {
                            palette.border
                        })
                        .text_xs()
                        .text_color(palette.text_primary)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _ev, _window, cx| {
                                if let Some(s) = this.action_sheet.as_mut() {
                                    s.set_field("run_id", rid.clone(), &desc_c);
                                }
                                cx.notify();
                            }),
                        )
                        .child(format!(
                            "{} — {} bundles, {} ops ({})",
                            run.run_id, run.bundle_count, run.op_count, run.started_at
                        ))
                })),
        )
}

fn render_clean_confirmation(
    sheet: &ActionSheetState,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let summary = sheet.selected_run_summary();
    let run_id = summary.map_or_else(
        || {
            sheet
                .values
                .get("run_id")
                .map_or("latest", String::as_str)
                .to_string()
        },
        |r| r.run_id.clone(),
    );
    let op_count = summary.map_or(0, |r| r.op_count);
    div()
        .p_3()
        .rounded_md()
        .bg(if palette.is_dark {
            rgba(0xD9_77_06_2A)
        } else {
            rgba(0xD9_77_06_18)
        })
        .border_1()
        .border_color(rgb(0xD9_77_06))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text_primary)
                .child(format!(
                    "Confirm rollback of run '{run_id}' ({op_count} recorded operations)?"
                )),
        )
        .child(
            div()
                .text_xs()
                .text_color(palette.text_secondary)
                .child("Source photos remain safe. Click 'Confirm Rollback' to execute."),
        )
        .child(action_button(
            "clean-cancel-confirm",
            "Keep Run",
            palette,
            false,
            cx.listener(|this, _ev, _window, cx| {
                if let Some(s) = this.action_sheet.as_mut() {
                    s.clean_confirm_pending = false;
                }
                cx.notify();
            }),
        ))
}

fn render_models_panel(
    sheet: &ActionSheetState,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let text = sheet
        .models_status
        .as_deref()
        .unwrap_or("Inspecting local model cache…");
    div()
        .p_3()
        .rounded_md()
        .bg(palette.surface_sidebar)
        .border_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text_primary)
                .child("Local Model & Taxonomy Cache"),
        )
        .child(
            div()
                .text_xs()
                .text_color(palette.text_secondary)
                .child(text.to_string()),
        )
        .child(run_action_button(
            "models-update-btn",
            "Update Models",
            palette,
            sheet.running,
            cx.listener(|this, _ev, _window, cx| {
                if this.action_sheet.as_ref().is_some_and(|s| s.running) {
                    return;
                }
                let desc = this
                    .commands
                    .iter()
                    .find(|d| d.id == CommandId::Models)
                    .cloned();
                if let (Some(d), Some(s)) = (desc, this.action_sheet.as_mut()) {
                    s.set_field("action", "update", &d);
                }
                this.run_active_action_sheet(cx);
                if let (Some(d), Some(s)) = (
                    this.commands
                        .iter()
                        .find(|d| d.id == CommandId::Models)
                        .cloned(),
                    this.action_sheet.as_mut(),
                ) {
                    s.set_field("action", "status", &d);
                }
            }),
        ))
}

fn render_update_panel(
    sheet: &ActionSheetState,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let status_text = match &sheet.update_check {
        Some(res) if res.update_available => format!(
            "Update available: {} (current {}). Self-replace is disabled in the desktop app (#116).",
            res.latest_version, res.current_version
        ),
        Some(res) => format!(
            "Up to date ({}, latest {}). Self-replace is disabled in the desktop app (#116).",
            res.current_version, res.latest_version
        ),
        None => {
            "Check-only mode: verifies the latest release on GitHub without replacing the binary (#116)."
                .to_string()
        }
    };
    div()
        .p_3()
        .rounded_md()
        .bg(palette.surface_sidebar)
        .border_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_xs()
                .text_color(palette.text_secondary)
                .child(status_text),
        )
        .child(action_button(
            "update-open-releases",
            "Open GitHub Releases",
            palette,
            false,
            cx.listener(|this, _ev, _window, cx| {
                if let Some(s) = this.action_sheet.as_mut() {
                    s.push_log("Opening GitHub Releases in browser…");
                }
                this.open_external_url(GITHUB_RELEASES_URL.to_string(), cx);
            }),
        ))
}

fn render_report_panel(
    sheet: &ActionSheetState,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let raw_copy = sheet
        .report_raw_preview
        .as_ref()
        .map(|s| s.as_ref().clone())
        .unwrap_or_default();
    let raw_save = raw_copy.clone();
    let raw_preview = sheet
        .report_raw_preview
        .as_ref()
        .map(|s| s.as_ref().clone());
    let ext = match sheet.values.get("format").map(String::as_str) {
        Some("csv") => "csv",
        Some("table") => "txt",
        _ => "json",
    };
    let suggested = format!("avicull_report.{ext}");
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(action_button(
                            "report-sort-species",
                            "Species",
                            palette,
                            sheet.report_sort_col == ReportSortColumn::Species,
                            cx.listener(|this, _ev, _window, cx| {
                                if let Some(s) = this.action_sheet.as_mut() {
                                    s.set_report_sort(ReportSortColumn::Species);
                                }
                                cx.notify();
                            }),
                        ))
                        .child(action_button(
                            "report-sort-count",
                            "Count",
                            palette,
                            sheet.report_sort_col == ReportSortColumn::Count,
                            cx.listener(|this, _ev, _window, cx| {
                                if let Some(s) = this.action_sheet.as_mut() {
                                    s.set_report_sort(ReportSortColumn::Count);
                                }
                                cx.notify();
                            }),
                        ))
                        .child(action_button(
                            "report-sort-conf",
                            "Mean Conf",
                            palette,
                            sheet.report_sort_col == ReportSortColumn::MeanConfidence,
                            cx.listener(|this, _ev, _window, cx| {
                                if let Some(s) = this.action_sheet.as_mut() {
                                    s.set_report_sort(ReportSortColumn::MeanConfidence);
                                }
                                cx.notify();
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(action_button(
                            "report-copy-btn",
                            "Copy Output",
                            palette,
                            false,
                            cx.listener(move |_this, _ev, _window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(raw_copy.clone()));
                            }),
                        ))
                        .child(action_button(
                            "report-save-btn",
                            "Save…",
                            palette,
                            false,
                            cx.listener(move |this, _ev, _window, cx| {
                                let start_dir = this
                                    .active_archive
                                    .clone()
                                    .unwrap_or_else(|| PathBuf::from("."));
                                let rx = cx.prompt_for_new_path(&start_dir, Some(&suggested));
                                let content = raw_save.clone();
                                cx.spawn(async move |this, cx| {
                                    let Ok(Ok(Some(dest))) = rx.await else {
                                        return;
                                    };
                                    let dest_for_write = dest.clone();
                                    let write_task = cx.background_executor().spawn(async move {
                                        avicull::types::write_file_atomically(
                                            &dest_for_write,
                                            content.as_bytes(),
                                        )
                                        .map_err(|e| e.to_string())
                                    });
                                    let write_res = write_task.await;
                                    let _ = this.update(cx, |app, cx| {
                                        if let Some(s) = app.action_sheet.as_mut() {
                                            match write_res {
                                                Ok(()) => {
                                                    let msg = format!(
                                                        "Saved report to '{}'",
                                                        dest.display()
                                                    );
                                                    s.push_log(msg.clone());
                                                    s.last_result = Some(Ok(msg));
                                                }
                                                Err(err) => {
                                                    let msg =
                                                        format!("Failed to save report: {err}");
                                                    s.push_log(msg.clone());
                                                    s.last_result = Some(Err(msg));
                                                }
                                            }
                                            cx.notify();
                                        }
                                    });
                                })
                                .detach();
                            }),
                        )),
                ),
        )
        .child(
            div()
                .p_2()
                .rounded_md()
                .bg(palette.surface_sidebar)
                .border_1()
                .border_color(palette.border)
                .flex()
                .flex_col()
                .gap_1()
                .children(sheet.report_rows.iter().take(50).map(|row| {
                    div()
                        .flex()
                        .flex_row()
                        .justify_between()
                        .text_xs()
                        .text_color(palette.text_primary)
                        .child(row.species.clone())
                        .child(format!("{}  |  {:.2}", row.count, row.mean_confidence))
                })),
        )
        .when_some(raw_preview.filter(|s| !s.is_empty()), |el, text| {
            el.child(
                div()
                    .id("report-raw-preview")
                    .max_h(px(160.0))
                    .overflow_y_scroll()
                    .p_2()
                    .rounded_md()
                    .bg(palette.surface_sidebar)
                    .border_1()
                    .border_color(palette.border)
                    .font_family("Menlo")
                    .text_xs()
                    .text_color(palette.text_secondary)
                    .child(text),
            )
        })
}

fn render_field_row(
    sheet: &ActionSheetState,
    field: &FieldDescriptor,
    desc: &CommandDescriptor,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let val = sheet.values.get(&field.key).cloned().unwrap_or_default();
    let key_owned = field.key.clone();
    let desc_c = desc.clone();
    let focused = sheet.focused_field.as_deref() == Some(field.key.as_str());

    let control = match &field.kind {
        FieldKind::Bool => {
            let enabled = is_truthy(&val);
            action_button(
                SharedString::from(format!("field-bool-{}", field.key)),
                if enabled { "On" } else { "Off" },
                palette,
                enabled,
                cx.listener(move |this, _ev, _window, cx| {
                    if let Some(s) = this.action_sheet.as_mut() {
                        s.toggle_bool(&key_owned, &desc_c);
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
        }
        FieldKind::Choice(options) => div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_1()
            .children(options.iter().map(|opt| {
                let is_sel = val == *opt;
                let opt_c = opt.clone();
                let key_c = field.key.clone();
                let desc_opt = desc.clone();
                action_button(
                    SharedString::from(format!("field-choice-{}-{opt}", field.key)),
                    opt.clone(),
                    palette,
                    is_sel,
                    cx.listener(move |this, _ev, _window, cx| {
                        if let Some(s) = this.action_sheet.as_mut() {
                            s.set_field(&key_c, opt_c.clone(), &desc_opt);
                        }
                        cx.notify();
                    }),
                )
            }))
            .into_any_element(),
        FieldKind::Text | FieldKind::Path | FieldKind::Directory | FieldKind::Number => div()
            .id(SharedString::from(format!("field-input-{}", field.key)))
            .w_full()
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .cursor_text()
            .bg(palette.surface_sidebar)
            .border_1()
            .border_color(if focused {
                palette.accent
            } else {
                palette.border
            })
            .text_xs()
            .text_color(if val.is_empty() {
                palette.text_muted
            } else {
                palette.text_primary
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _ev, _window, cx| {
                    if let Some(s) = this.action_sheet.as_mut() {
                        s.focused_field = Some(key_owned.clone());
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(if val.is_empty() {
                if focused {
                    "|".to_string()
                } else {
                    field
                        .default_value
                        .clone()
                        .unwrap_or_else(|| "Click to edit…".to_string())
                }
            } else if focused {
                format!("{val}|")
            } else {
                val
            })
            .into_any_element(),
    };

    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.text_primary)
                        .child(if field.required {
                            format!("{} *", field.label)
                        } else {
                            field.label.clone()
                        }),
                )
                .when_some(field.long_flag.clone(), |el, flag| {
                    el.child(div().text_xs().text_color(palette.text_muted).child(flag))
                }),
        )
        .child(control)
        .child(
            div()
                .text_xs()
                .text_color(palette.text_muted)
                .child(field.help.clone()),
        )
}

fn render_cli_preview(
    sheet: &ActionSheetState,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let preview = sheet.cli_preview.clone();
    div()
        .p_2p5()
        .rounded_md()
        .bg(palette.surface_sidebar)
        .border_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text_secondary)
                        .child("Equivalent CLI Command"),
                )
                .child(action_button(
                    "action-sheet-copy-cli",
                    "Copy",
                    palette,
                    false,
                    cx.listener(move |_this, _ev, _window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(preview.clone()));
                    }),
                )),
        )
        .child(
            div()
                .font_family("Menlo")
                .text_xs()
                .text_color(palette.text_primary)
                .child(sheet.cli_preview.clone()),
        )
}

fn render_progress_and_logs(sheet: &ActionSheetState, palette: &ThemePalette) -> impl IntoElement {
    let pct = sheet.progress.as_ref().and_then(|p| {
        p.total.filter(|&t| t > 0).map(|t| {
            let ratio = (p.current as f32 / t as f32).clamp(0.0, 1.0);
            ratio * 100.0
        })
    });
    div()
        .p_2p5()
        .rounded_md()
        .bg(palette.surface_sidebar)
        .border_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .gap_1p5()
        .when_some(sheet.progress.as_ref(), |el, prog| {
            el.child(
                div()
                    .text_xs()
                    .text_color(palette.text_primary)
                    .child(match prog.total {
                        Some(t) => {
                            format!("[{}] {}/{} — {}", prog.stage, prog.current, t, prog.message)
                        }
                        None => format!("[{}] {}", prog.stage, prog.message),
                    }),
            )
            .when_some(pct, |inner, width_pct| {
                inner.child(
                    div()
                        .w_full()
                        .h(px(4.0))
                        .rounded_sm()
                        .bg(palette.border)
                        .child(
                            div()
                                .h(px(4.0))
                                .rounded_sm()
                                .bg(palette.accent)
                                .w(gpui::relative(width_pct / 100.0)),
                        ),
                )
            })
        })
        .when_some(sheet.last_result.as_ref(), |el, res| {
            let (color, text) = match res {
                Ok(msg) => (palette.confirmed, msg.clone()),
                Err(err) => (palette.error, err.clone()),
            };
            el.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(text),
            )
        })
        .when(!sheet.log_lines.is_empty(), |el| {
            el.child(
                div()
                    .id("action-sheet-log-scroll")
                    .max_h(px(140.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(sheet.log_lines.iter().map(|line| {
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child(line.clone())
                    })),
            )
        })
}

fn action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    palette: &ThemePalette,
    primary: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let hover_border = if primary {
        palette.border_focus
    } else {
        palette.accent
    };
    div()
        .id(id.into())
        .px_2p5()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .bg(if primary {
            palette.accent
        } else {
            palette.surface_elevated
        })
        .border_1()
        .border_color(if primary {
            palette.accent
        } else {
            palette.border
        })
        .hover(move |s| s.border_color(hover_border))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if primary {
            rgb(0xFF_FF_FF).into()
        } else {
            palette.text_primary
        })
        .on_mouse_down(MouseButton::Left, on_click)
        .child(label.into())
}

fn run_action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    palette: &ThemePalette,
    disabled: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let el = div()
        .id(id.into())
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(if disabled {
            palette.surface_sidebar
        } else {
            palette.accent
        })
        .border_1()
        .border_color(if disabled {
            palette.border
        } else {
            palette.accent
        })
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if disabled {
            palette.text_muted
        } else {
            rgb(0xFF_FF_FF).into()
        })
        .child(label.into());
    if disabled {
        el.cursor_default()
    } else {
        el.cursor_pointer()
            .hover(|s| s.border_color(palette.border_focus))
            .on_mouse_down(MouseButton::Left, on_click)
    }
}
