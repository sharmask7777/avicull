//! Root Hybrid A + C GPUI workspace shell for `avicull_gui`.
//!
//! Coordinates the title bar, collapsible left sidebar, active view slot,
//! collapsible right inspector slot, bottom status bar, `⌘K` Command Palette,
//! error banner, and clean placeholder hooks for Tasks 8–10.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use avicull::catalog::service::{CatalogSnapshot, HtmlSyncCoordinator};
use avicull::cli_descriptors::{all_command_descriptors, CommandDescriptor, CommandId};
use avicull::help::HelpTopic;
use avicull::organizer::rollup_sync::BundleUndoEntry;
use avicull::types::{CancelToken, OrganizationMode, RenderCatalogConfig, RoutingTier};
use gpui::{
    div, prelude::*, px, rgba, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    PathPromptOptions, SharedString, Window, WindowAppearance,
};

use crate::help_view::{render_help_view, HelpViewState};
use crate::os_open::open_path_in_default_app;
use crate::palette::{render_palette_overlay, CommandPalette, PaletteItem, PaletteItemKind};
use crate::prefs::GuiPrefs;
use crate::sidebar::render_sidebar;
use crate::texture_cache::TextureCache;
use crate::theme::ThemePalette;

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
    /// Currently open Loupe state, if any.
    pub loupe: Option<LoupeState>,
    /// Fuzzy `⌘K` Command Palette state.
    pub palette: CommandPalette,
    /// Searchable Help Guide state covering all 9 `HelpTopic` manuals.
    pub help_state: HelpViewState,
    /// Bounded toast queue shown in the bottom status bar.
    pub toasts: VecDeque<ToastItem>,
    /// Persistent non-blocking error banner shown beneath the title bar.
    pub error_banner: Option<String>,
    /// Active background operation progress & cancel handle.
    pub active_job: Option<ActiveJob>,
    /// In-session undo stack populated by instant curation edits (Tasks 8–9).
    pub undo_stack: Vec<Vec<BundleUndoEntry>>,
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
    persist_prefs: bool,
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
        let commands = all_command_descriptors();
        let palette = CommandPalette::new(&commands);
        let sidebar_width = prefs.left_width.clamp(200.0, 240.0);
        Self {
            prefs,
            snapshot: None,
            active_archive: None,
            active_view: ActiveView::CatalogGrid,
            active_action_sheet: None,
            loupe: None,
            palette,
            help_state: HelpViewState::default(),
            toasts: VecDeque::new(),
            error_banner: None,
            active_job: None,
            undo_stack: Vec::new(),
            html_sync: HtmlSyncCoordinator::new(),
            grid_cache: Arc::new(TextureCache::grid()),
            loupe_cache: Arc::new(TextureCache::loupe()),
            commands,
            sidebar_width,
            is_loading_archive: false,
            focus_handle: cx.focus_handle(),
            next_toast_id: 1,
            archive_load_gen: 0,
            persist_prefs: persist,
        }
    }

    /// Loads an archive snapshot asynchronously off the UI thread via [`CatalogSnapshot::load`].
    ///
    /// Uses a monotonically increasing generation counter so slower superseded archive loads
    /// never overwrite a newer selection. Missing or corrupt manifests surface an error banner
    /// and toast without panicking.
    pub fn open_archive(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.archive_load_gen = self.archive_load_gen.wrapping_add(1);
        let req_gen = self.archive_load_gen;
        self.is_loading_archive = true;
        let bg_path = path.clone();
        let load_task = cx
            .background_executor()
            .spawn(async move { CatalogSnapshot::load(&bg_path, None).map_err(|e| e.to_string()) });
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = load_task.await;
            let _ = this.update(cx, |app, cx| {
                if app.archive_load_gen != req_gen {
                    return;
                }
                app.apply_archive_load_result(path, result, cx);
            });
        })
        .detach();
    }

    fn apply_archive_load_result(
        &mut self,
        path: PathBuf,
        result: std::result::Result<CatalogSnapshot, String>,
        cx: &mut Context<Self>,
    ) {
        self.is_loading_archive = false;
        match result {
            Ok(snap) => {
                let count = snap.rows.len();
                let mode = mode_badge_label(snap.mode);
                self.snapshot = Some(Arc::new(snap));
                self.active_archive = Some(path.clone());
                self.error_banner = None;
                self.loupe = None;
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
        self.active_view = view;
        if view != ActiveView::HelpGuide {
            self.help_state.search_focused = false;
        }
        cx.notify();
    }

    /// Opens the action sheet for `id`, routing [`CommandId::Help`] straight to the Help Guide.
    pub fn open_action_sheet(&mut self, id: CommandId, cx: &mut Context<Self>) {
        if id == CommandId::Help {
            self.active_action_sheet = None;
            self.set_active_view(ActiveView::HelpGuide, cx);
            return;
        }
        self.active_action_sheet = Some(id);
        cx.notify();
    }

    /// Closes any open action sheet modal.
    pub fn close_action_sheet(&mut self, cx: &mut Context<Self>) {
        self.active_action_sheet = None;
        cx.notify();
    }

    /// Opens the `⌘K` Command Palette.
    pub fn open_palette(&mut self, cx: &mut Context<Self>) {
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

    /// Regenerates only the active archive's HTML catalog if dirty and opens `catalog.html`
    /// off the UI thread so unrelated dirty roots are not flushed and the UI never blocks.
    pub fn open_html_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.active_archive.clone() else {
            self.push_toast(ToastLevel::Warning, "No archive open", None, cx);
            return;
        };
        let needs_flush = self.html_sync.is_dirty(&root);
        let html_path = root.join("catalog.html");
        let bg_root = root;
        let bg_html = html_path;

        let task = cx.background_executor().spawn(async move {
            if needs_flush {
                let cfg = RenderCatalogConfig {
                    input: bg_root,
                    output_file: None,
                    trip_name: None,
                    mode: None,
                    no_thumbnails: false,
                };
                if let Err(err) = avicull::organizer::render_catalog_standalone(&cfg) {
                    return Err((
                        "Failed to refresh catalog.html".to_string(),
                        err.to_string(),
                        ToastLevel::Error,
                    ));
                }
            }
            if !bg_html.exists() {
                return Err((
                    "catalog.html not found — run Render Catalog first".to_string(),
                    bg_html.display().to_string(),
                    ToastLevel::Warning,
                ));
            }
            if let Err(err) = open_path_in_default_app(&bg_html) {
                return Err((
                    "Could not open catalog.html".to_string(),
                    err.to_string(),
                    ToastLevel::Error,
                ));
            }
            Ok(())
        });

        cx.spawn(async move |this, cx| {
            if let Err((msg, detail, level)) = task.await {
                let _ = this.update(cx, |app, cx| {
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
            let _ = self.prefs.save();
        }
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
            } else if self.help_state.search_focused {
                self.help_state.search_focused = false;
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
                    if let Some(ch) = &event.keystroke.key_char {
                        let clean: String = ch.chars().filter(|c| !c.is_control()).collect();
                        if !clean.is_empty() {
                            self.help_state.query.push_str(&clean);
                            cx.notify();
                        }
                    } else if key.len() == 1 {
                        self.help_state.query.push_str(key);
                        cx.notify();
                    }
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }

        if !mods.platform && !mods.control && !mods.alt && key == "i" {
            self.toggle_inspector(cx);
            cx.stop_propagation();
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
                    .truncate()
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
                            .child("Open an Archive Folder"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_secondary)
                            .child("Select any folder organized with avicull to review photos, apply instant corrections, and run CLI workflows with plain-English guidance."),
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
        let toast_el = if let Some(toast) = self.toasts.back() {
            let dot_color = match toast.level {
                ToastLevel::Info => palette.accent,
                ToastLevel::Success => palette.confirmed,
                ToastLevel::Warning => palette.review,
                ToastLevel::Error => palette.error,
            };
            let toast_id = toast.id;
            let text = toast.message.clone();
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(dot_color))
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_primary)
                        .truncate()
                        .child(text),
                )
                .child(
                    div()
                        .id("status-dismiss-toast")
                        .px_1()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .hover(|s| s.text_color(palette.text_primary))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.dismiss_toast(toast_id, cx);
                        }))
                        .child("×"),
                )
        } else {
            div().flex().flex_row().items_center().min_w_0().child(
                div()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .truncate()
                    .child("Ready · ⌘K Commands · ⌘B Sidebar · I Inspector"),
            )
        };

        let job_el = self.active_job.as_ref().map(|job| {
            let pct = job.total.filter(|&t| t > 0).map_or(0.35_f32, |t| {
                (job.current as f32 / t as f32).clamp(0.0, 1.0)
            });
            let bar_width = (pct * 120.0).round();
            div()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_secondary)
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

        let center_content = match self.active_view {
            ActiveView::HelpGuide => render_help_view(self, &palette, cx).into_any_element(),
            ActiveView::CatalogGrid if self.snapshot.is_none() => {
                self.render_empty_state(&palette, cx).into_any_element()
            }
            ActiveView::CatalogGrid => self
                .render_catalog_grid_placeholder(&palette)
                .into_any_element(),
            view => self
                .render_secondary_view_placeholder(view, &palette)
                .into_any_element(),
        };

        let show_inspector = self.prefs.right_inspector_open
            && self.snapshot.is_some()
            && self.active_view != ActiveView::HelpGuide;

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
                        el.child(self.render_inspector_placeholder(&palette))
                    }),
            )
            .child(self.render_status_bar(&palette, cx))
            .when_some(self.loupe.clone(), |el, loupe| {
                el.child(self.render_loupe_placeholder(&loupe, &palette, cx))
            })
            .when_some(self.active_action_sheet, |el, cmd_id| {
                el.child(self.render_action_sheet_placeholder(cmd_id, &palette, cx))
            })
            .when(self.palette.is_open, |el| {
                el.child(render_palette_overlay(self, &palette, cx))
            })
    }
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
