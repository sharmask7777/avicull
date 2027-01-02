//! Virtualized uniform-height photo grid, filter toolbar, and multi-selection bar.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use avicull::catalog::service::{CatalogFilter, CatalogRow, CatalogSnapshot, CatalogSort};
use avicull::types::{AssetCategory, ReviewState, RoutingTier};
use gpui::{
    div, img, prelude::*, px, rgba, uniform_list, Context, FontWeight, ImageSource, MouseButton,
    ObjectFit, SharedString, UniformListScrollHandle,
};

use crate::app::AvicullApp;
use crate::texture_cache::{CachedImage, TextureCache};
use crate::theme::ThemePalette;

/// Minimum card width in logical pixels.
pub const MIN_CARD_WIDTH: f32 = 140.0;
/// Maximum card width in logical pixels.
pub const MAX_CARD_WIDTH: f32 = 320.0;
/// Default card width in logical pixels.
pub const DEFAULT_CARD_WIDTH: f32 = 200.0;
/// Horizontal/vertical gap between grid cards in logical pixels.
const GRID_GAP: f32 = 10.0;
/// Number of extra rows pre-fetched above/below the visible viewport.
const OVERSCAN_ROWS: usize = 2;

/// Status pill filter applied in addition to [`CatalogFilter`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusFilter {
    #[default]
    All,
    Confirmed,
    NeedsReview,
    NoSubject,
    HumanValidated,
    HumanCorrected,
}

impl StatusFilter {
    /// All status pills in display order.
    pub const ALL: &'static [Self] = &[
        Self::All,
        Self::Confirmed,
        Self::NeedsReview,
        Self::NoSubject,
        Self::HumanValidated,
        Self::HumanCorrected,
    ];

    /// Display label for the status pill.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Confirmed => "Confirmed",
            Self::NeedsReview => "Needs Review",
            Self::NoSubject => "No Subject",
            Self::HumanValidated => "Human-Validated",
            Self::HumanCorrected => "Human-Corrected",
        }
    }

    /// Stable element ID slug.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Confirmed => "confirmed",
            Self::NeedsReview => "needs-review",
            Self::NoSubject => "no-subject",
            Self::HumanValidated => "human-validated",
            Self::HumanCorrected => "human-corrected",
        }
    }

    fn matches(self, row: &CatalogRow) -> bool {
        match self {
            Self::All => true,
            Self::Confirmed => row.routing_tier == RoutingTier::ConfirmedSpecies,
            Self::NeedsReview => row.routing_tier == RoutingTier::NeedsReview,
            Self::NoSubject => row.routing_tier == RoutingTier::NoBirdDetected,
            Self::HumanValidated => row.review_state == ReviewState::HumanValidated,
            Self::HumanCorrected => row.review_state == ReviewState::HumanCorrected,
        }
    }
}

/// Counts for each [`StatusFilter`] pill computed over the active snapshot.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StatusCounts {
    pub all: usize,
    pub confirmed: usize,
    pub needs_review: usize,
    pub no_subject: usize,
    pub human_validated: usize,
    pub human_corrected: usize,
}

impl StatusCounts {
    /// Returns the count corresponding to `filter`.
    #[must_use]
    pub const fn for_filter(self, filter: StatusFilter) -> usize {
        match filter {
            StatusFilter::All => self.all,
            StatusFilter::Confirmed => self.confirmed,
            StatusFilter::NeedsReview => self.needs_review,
            StatusFilter::NoSubject => self.no_subject,
            StatusFilter::HumanValidated => self.human_validated,
            StatusFilter::HumanCorrected => self.human_corrected,
        }
    }
}

/// State for the virtualized catalog grid, filters, sorting, and multi-selection.
pub struct CatalogGridState {
    pub status_filter: StatusFilter,
    pub category_filter: Option<AssetCategory>,
    pub subdirectory_filter: Option<String>,
    pub search_query: String,
    pub sort: CatalogSort,
    pub search_focused: bool,
    pub density: f32,
    /// When enabled, scrolling evicted (`SF_DATALESS`) thumbnails into view attempts to load them.
    pub lazy_load_evicted: bool,
    pub viewport_generation: u64,
    /// Indices into [`CatalogSnapshot::rows`] matching the active filters and sort.
    pub filtered_indices: Arc<Vec<usize>>,
    /// Active cursor position inside [`Self::filtered_indices`].
    pub active_index: Option<usize>,
    /// Selected bundle IDs (supports single, shift-range, cmd-toggle, and cmd-a).
    pub selected_bundle_ids: Arc<HashSet<String>>,
    selection_anchor: Option<usize>,
    pub scroll_handle: UniformListScrollHandle,
    last_visible_range: Option<Range<usize>>,
    pub last_columns: usize,
    pub status_counts: StatusCounts,
    pub available_categories: Vec<AssetCategory>,
}

impl Default for CatalogGridState {
    fn default() -> Self {
        Self {
            status_filter: StatusFilter::All,
            category_filter: None,
            subdirectory_filter: None,
            search_query: String::new(),
            sort: CatalogSort::CaptureDateDesc,
            search_focused: false,
            density: DEFAULT_CARD_WIDTH,
            lazy_load_evicted: false,
            viewport_generation: 0,
            filtered_indices: Arc::new(Vec::new()),
            active_index: None,
            selected_bundle_ids: Arc::new(HashSet::new()),
            selection_anchor: None,
            scroll_handle: UniformListScrollHandle::new(),
            last_visible_range: None,
            last_columns: 4,
            status_counts: StatusCounts::default(),
            available_categories: Vec::new(),
        }
    }
}

impl CatalogGridState {
    /// Recomputes [`Self::filtered_indices`] from `snap` using the current filters and sort order.
    pub fn recompute(&mut self, snap: &CatalogSnapshot) {
        let prev_active_id = self
            .active_index
            .and_then(|pos| self.filtered_indices.get(pos))
            .and_then(|&row_idx| snap.rows.get(row_idx))
            .map(|r| r.bundle_id.clone());
        let prev_active_pos = self.active_index;

        let filter = CatalogFilter {
            category: self.category_filter.clone(),
            subdirectory: self.subdirectory_filter.clone(),
            search_query: {
                let q = self.search_query.trim();
                if q.is_empty() {
                    None
                } else {
                    Some(q.to_string())
                }
            },
            ..CatalogFilter::default()
        };

        let mut indices = snap.filter_and_sort(&filter, self.sort);
        if self.status_filter != StatusFilter::All {
            indices.retain(|&row_idx| {
                snap.rows
                    .get(row_idx)
                    .is_some_and(|row| self.status_filter.matches(row))
            });
        }
        self.filtered_indices = Arc::new(indices);

        let visible_ids: HashSet<&str> = self
            .filtered_indices
            .iter()
            .filter_map(|&ri| snap.rows.get(ri).map(|r| r.bundle_id.as_str()))
            .collect();
        Arc::make_mut(&mut self.selected_bundle_ids).retain(|id| visible_ids.contains(id.as_str()));

        self.active_index = if self.filtered_indices.is_empty() {
            None
        } else if let Some(prev_id) = prev_active_id {
            self.filtered_indices
                .iter()
                .position(|&ri| snap.rows.get(ri).is_some_and(|r| r.bundle_id == prev_id))
                .or_else(|| {
                    let max_index = self.filtered_indices.len() - 1;
                    prev_active_pos.map(|pos| pos.min(max_index))
                })
                .or(Some(0))
        } else {
            Some(0)
        };
        if let Some(pos) = self.active_index {
            if self
                .selection_anchor
                .is_none_or(|a| a >= self.filtered_indices.len())
            {
                self.selection_anchor = Some(pos);
            }
        } else {
            self.selection_anchor = None;
        }

        let mut counts = StatusCounts {
            all: snap.rows.len(),
            ..StatusCounts::default()
        };
        let mut categories = HashSet::new();
        for row in &snap.rows {
            match row.routing_tier {
                RoutingTier::ConfirmedSpecies => counts.confirmed += 1,
                RoutingTier::NeedsReview => counts.needs_review += 1,
                RoutingTier::NoBirdDetected => counts.no_subject += 1,
            }
            match row.review_state {
                ReviewState::HumanValidated => counts.human_validated += 1,
                ReviewState::HumanCorrected => counts.human_corrected += 1,
                ReviewState::None => {}
            }
            categories.insert(row.category.clone());
        }
        self.status_counts = counts;
        let mut sorted_categories: Vec<AssetCategory> = categories.into_iter().collect();
        sorted_categories.sort_by_key(|c| c.as_str().to_string());
        self.available_categories = sorted_categories;
    }

    /// Returns cached [`StatusCounts`] computed during the last [`Self::recompute`].
    #[must_use]
    pub fn status_counts(&self, _snap: &CatalogSnapshot) -> StatusCounts {
        self.status_counts
    }

    /// Returns the snapshot row index for the currently active item, if any.
    #[must_use]
    pub fn active_row_index(&self) -> Option<usize> {
        self.active_index
            .and_then(|pos| self.filtered_indices.get(pos).copied())
    }

    /// Returns the currently active [`CatalogRow`], if any.
    #[must_use]
    pub fn active_row<'a>(&self, snap: &'a CatalogSnapshot) -> Option<&'a CatalogRow> {
        self.active_row_index().and_then(|ri| snap.rows.get(ri))
    }

    /// Selects a single item by its position in [`Self::filtered_indices`].
    pub fn select_single(&mut self, filtered_pos: usize, snap: &CatalogSnapshot) {
        let Some(&row_idx) = self.filtered_indices.get(filtered_pos) else {
            return;
        };
        let Some(row) = snap.rows.get(row_idx) else {
            return;
        };
        let selected = Arc::make_mut(&mut self.selected_bundle_ids);
        selected.clear();
        selected.insert(row.bundle_id.clone());
        self.active_index = Some(filtered_pos);
        self.selection_anchor = Some(filtered_pos);
    }

    /// Extends the selection from the anchor to `filtered_pos` (Shift-click semantics).
    pub fn extend_select(&mut self, filtered_pos: usize, snap: &CatalogSnapshot) {
        if filtered_pos >= self.filtered_indices.len() {
            return;
        }
        let anchor = self.selection_anchor.unwrap_or(filtered_pos);
        let (lo, hi) = if anchor <= filtered_pos {
            (anchor, filtered_pos)
        } else {
            (filtered_pos, anchor)
        };
        let selected = Arc::make_mut(&mut self.selected_bundle_ids);
        selected.clear();
        for pos in lo..=hi {
            if let Some(row) = self
                .filtered_indices
                .get(pos)
                .and_then(|&ri| snap.rows.get(ri))
            {
                selected.insert(row.bundle_id.clone());
            }
        }
        self.active_index = Some(filtered_pos);
    }

    /// Toggles membership of `filtered_pos` in the multi-selection (Cmd-click semantics).
    pub fn toggle_select(&mut self, filtered_pos: usize, snap: &CatalogSnapshot) {
        let Some(row) = self
            .filtered_indices
            .get(filtered_pos)
            .and_then(|&ri| snap.rows.get(ri))
        else {
            return;
        };
        let selected = Arc::make_mut(&mut self.selected_bundle_ids);
        if !selected.remove(&row.bundle_id) {
            selected.insert(row.bundle_id.clone());
        }
        self.active_index = Some(filtered_pos);
        self.selection_anchor = Some(filtered_pos);
    }

    /// Selects every item currently matching the active filters (`⌘A`).
    pub fn select_all(&mut self, snap: &CatalogSnapshot) {
        let selected = Arc::make_mut(&mut self.selected_bundle_ids);
        selected.clear();
        for &ri in self.filtered_indices.iter() {
            if let Some(row) = snap.rows.get(ri) {
                selected.insert(row.bundle_id.clone());
            }
        }
        if !self.filtered_indices.is_empty() && self.active_index.is_none() {
            self.active_index = Some(0);
            self.selection_anchor = Some(0);
        }
    }

    /// Clears the multi-selection set without changing the active cursor.
    pub fn clear_selection(&mut self) {
        Arc::make_mut(&mut self.selected_bundle_ids).clear();
    }

    /// Moves the active cursor by `delta`, clamping to `0..filtered_indices.len()`.
    pub fn move_active(&mut self, delta: isize, snap: &CatalogSnapshot) -> bool {
        let len = self.filtered_indices.len();
        if len == 0 {
            return false;
        }
        let current = self.active_index.unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, len as isize - 1) as usize;
        if self.active_index == Some(next) {
            return false;
        }
        self.active_index = Some(next);
        self.selection_anchor = Some(next);
        let selected = Arc::make_mut(&mut self.selected_bundle_ids);
        selected.clear();
        if let Some(row) = self
            .filtered_indices
            .get(next)
            .and_then(|&ri| snap.rows.get(ri))
        {
            selected.insert(row.bundle_id.clone());
        }
        let row_pos = next / self.last_columns.max(1);
        self.scroll_handle
            .scroll_to_item(row_pos, gpui::ScrollStrategy::Nearest);
        true
    }

    /// Advances the active cursor to the next filtered item, returning `true` if moved.
    pub fn advance_next(&mut self, snap: &CatalogSnapshot) -> bool {
        self.move_active(1, snap)
    }

    /// Computes how many cards fit in `container_width` at the current density.
    #[must_use]
    pub fn columns_for_width(&self, container_width: f32) -> usize {
        let card_w = self.density.clamp(MIN_CARD_WIDTH, MAX_CARD_WIDTH);
        let cols = ((container_width + GRID_GAP) / (card_w + GRID_GAP)).floor() as usize;
        cols.max(1)
    }

    /// Bumps the viewport generation on `cache` whenever the visible row range changes.
    pub fn bump_viewport_if_changed(
        &mut self,
        visible_rows: Range<usize>,
        cache: &TextureCache,
    ) -> bool {
        if self.last_visible_range.as_ref() == Some(&visible_rows) {
            return false;
        }
        self.last_visible_range = Some(visible_rows);
        let baseline = self
            .viewport_generation
            .max(cache.current_generation())
            .saturating_add(1);
        self.viewport_generation = baseline;
        cache.set_viewport_generation(self.viewport_generation);
        true
    }

    /// Cycles through the available sort orders.
    pub fn cycle_sort(&mut self) {
        self.sort = match self.sort {
            CatalogSort::CaptureDateDesc => CatalogSort::CaptureDateAsc,
            CatalogSort::CaptureDateAsc => CatalogSort::ConfidenceDesc,
            CatalogSort::ConfidenceDesc => CatalogSort::ConfidenceAsc,
            CatalogSort::ConfidenceAsc => CatalogSort::SpeciesAsc,
            CatalogSort::SpeciesAsc => CatalogSort::FilenameAsc,
            CatalogSort::FilenameAsc => CatalogSort::CaptureDateDesc,
        };
    }

    /// Returns a concise display label for the current sort order.
    #[must_use]
    pub const fn sort_label(sort: CatalogSort) -> &'static str {
        match sort {
            CatalogSort::CaptureDateDesc => "Date ↓",
            CatalogSort::CaptureDateAsc => "Date ↑",
            CatalogSort::ConfidenceDesc => "Conf ↓",
            CatalogSort::ConfidenceAsc => "Conf ↑",
            CatalogSort::SpeciesAsc => "Species A–Z",
            CatalogSort::FilenameAsc => "File A–Z",
        }
    }
}

/// Renders the virtualized catalog grid, filter bar, and floating multi-selection bar.
pub fn render_catalog_grid(
    app: &mut AvicullApp,
    palette: &ThemePalette,
    container_width: f32,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let Some(snap) = app.snapshot.clone() else {
        return div()
            .id("catalog-grid-empty")
            .size_full()
            .into_any_element();
    };
    let counts = app.grid.status_counts;
    let cols = app.grid.columns_for_width(container_width);
    app.grid.last_columns = cols;
    let total_items = app.grid.filtered_indices.len();
    let total_rows = total_items.div_ceil(cols);
    let card_height = (app.grid.density * 0.85).round().clamp(140.0, 280.0);

    let toolbar = render_filter_toolbar(app, counts, palette, cx);
    let multi_count = app.grid.selected_bundle_ids.len();

    let grid_body = if total_items == 0 {
        div()
            .id("catalog-grid-no-matches")
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.text_secondary)
                    .child("No photos match the current filters."),
            )
            .child(
                div()
                    .id("grid-reset-filters-btn")
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(palette.surface_card)
                    .border_1()
                    .border_color(palette.border)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(palette.accent)
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.reset_grid_filters(cx);
                    }))
                    .child("Clear Filters"),
            )
            .into_any_element()
    } else {
        let filtered = Arc::clone(&app.grid.filtered_indices);
        let active_idx = app.grid.active_index;
        let selected = Arc::clone(&app.grid.selected_bundle_ids);
        let cache = Arc::clone(&app.grid_cache);
        let root = snap.archive_root.clone();
        let palette_copy = *palette;
        let entity = cx.entity().clone();
        let scroll_handle = app.grid.scroll_handle.clone();
        let lazy_load_evicted = app.grid.lazy_load_evicted;

        uniform_list(
            "catalog-virtual-grid",
            total_rows,
            move |range, _window, cx| {
                let gen = entity.update(cx, |this, _| {
                    this.grid.bump_viewport_if_changed(range.clone(), &cache);
                    this.grid.viewport_generation
                });

                // Pre-fetch visible rows + small overscan window.
                let pre_start = range.start.saturating_sub(OVERSCAN_ROWS);
                let pre_end = (range.end + OVERSCAN_ROWS).min(total_rows);
                for r in pre_start..pre_end {
                    let start = r * cols;
                    let end = (start + cols).min(filtered.len());
                    for &row_idx in &filtered[start..end] {
                        if let Some(row) = snap.rows.get(row_idx) {
                            if should_request_thumbnail(row.is_evicted, lazy_load_evicted) {
                                cache.request(
                                    format!("grid:{}", row.bundle_id),
                                    row.clone(),
                                    root.clone(),
                                    false,
                                    gen,
                                );
                            }
                        }
                    }
                }

                let mut out = Vec::with_capacity(range.len());
                for row_num in range {
                    let start = row_num * cols;
                    let end = (start + cols).min(filtered.len());
                    let mut row_el = div()
                        .w_full()
                        .h(px(card_height + GRID_GAP))
                        .flex()
                        .flex_row()
                        .gap(px(GRID_GAP))
                        .px_3()
                        .pb(px(GRID_GAP));

                    for (pos, &row_idx) in filtered.iter().enumerate().take(end).skip(start) {
                        let Some(row) = snap.rows.get(row_idx) else {
                            continue;
                        };
                        let is_active = active_idx == Some(pos);
                        let is_selected = selected.contains(&row.bundle_id);
                        let cached = cache.get(&format!("grid:{}", row.bundle_id));
                        let entity_click = entity.clone();

                        let card = render_grid_card(
                            row,
                            pos,
                            card_height,
                            is_active,
                            is_selected,
                            cached,
                            &palette_copy,
                            move |ev, _window, cx| {
                                let shift = ev.modifiers.shift;
                                let cmd = ev.modifiers.platform;
                                let is_double = ev.click_count >= 2;
                                entity_click.update(cx, |this, cx| {
                                    this.handle_grid_card_click(pos, shift, cmd, cx);
                                    if is_double {
                                        this.handle_grid_card_double_click(pos, cx);
                                    }
                                });
                            },
                        );
                        row_el = row_el.child(div().flex_1().min_w_0().child(card));
                    }

                    // Pad incomplete final row so cards keep uniform width.
                    for _ in end..(start + cols) {
                        row_el = row_el.child(div().flex_1().min_w_0());
                    }

                    out.push(row_el);
                }
                out
            },
        )
        .track_scroll(&scroll_handle)
        .flex_1()
        .min_h_0()
        .w_full()
        .into_any_element()
    };

    div()
        .id("catalog-grid-root")
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(palette.surface_base)
        .child(toolbar)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .pt_2()
                .flex()
                .flex_col()
                .child(grid_body),
        )
        .when(multi_count >= 2, |el| {
            el.child(render_multi_selection_bar(multi_count, palette, cx))
        })
        .into_any_element()
}

fn render_filter_toolbar(
    app: &AvicullApp,
    counts: StatusCounts,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let mut status_pills = div().flex().flex_row().flex_wrap().items_center().gap_1p5();
    for &status in StatusFilter::ALL {
        let active = app.grid.status_filter == status;
        let count = counts.for_filter(status);
        status_pills = status_pills.child(
            div()
                .id(SharedString::from(format!("status-pill-{}", status.slug())))
                .px_2()
                .py_0p5()
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .bg(if active {
                    palette.accent_subtle
                } else {
                    palette.surface_card
                })
                .border_1()
                .border_color(if active {
                    palette.accent
                } else {
                    palette.border
                })
                .text_color(if active {
                    palette.accent
                } else {
                    palette.text_secondary
                })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.set_grid_status_filter(status, cx);
                }))
                .child(format!("{} ({count})", status.label())),
        );
    }

    let search_text = if app.grid.search_query.is_empty() {
        "Search species, stem, location…".to_string()
    } else {
        app.grid.search_query.clone()
    };

    let categories = app.grid.available_categories.clone();

    let category_label = app
        .grid
        .category_filter
        .as_ref()
        .map_or_else(|| "All Categories".to_string(), |c| c.as_str().to_string());
    let subdir_label = app
        .grid
        .subdirectory_filter
        .clone()
        .unwrap_or_else(|| "All Trips".to_string());

    div()
        .id("catalog-filter-toolbar")
        .w_full()
        .flex_shrink_0()
        .px_3()
        .py_2()
        .bg(palette.surface_sidebar)
        .border_b_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .id("grid-search-input")
                        .flex_1()
                        .min_w_0()
                        .max_w(px(320.0))
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(palette.surface_card)
                        .border_1()
                        .border_color(if app.grid.search_focused {
                            palette.border_focus
                        } else {
                            palette.border
                        })
                        .cursor_text()
                        .text_xs()
                        .text_color(if app.grid.search_query.is_empty() {
                            palette.text_muted
                        } else {
                            palette.text_primary
                        })
                        .truncate()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.grid.search_focused = true;
                            this.inspector.blur_species_input();
                            cx.notify();
                        }))
                        .child(search_text),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id("grid-category-cycle")
                                .max_w(px(140.0))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(palette.surface_card)
                                .border_1()
                                .border_color(palette.border)
                                .hover(|s| s.border_color(palette.accent))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(palette.text_primary)
                                .truncate()
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    let next =
                                        cycle_option(&categories, &this.grid.category_filter);
                                    this.set_grid_category_filter(next, cx);
                                }))
                                .child(category_label),
                        )
                        .child(
                            div()
                                .id("grid-subdir-cycle")
                                .max_w(px(140.0))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(palette.surface_card)
                                .border_1()
                                .border_color(palette.border)
                                .hover(|s| s.border_color(palette.accent))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(palette.text_primary)
                                .truncate()
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    let dirs = this
                                        .snapshot
                                        .as_ref()
                                        .map(|s| s.directories.clone())
                                        .unwrap_or_default();
                                    let next = cycle_option(&dirs, &this.grid.subdirectory_filter);
                                    this.set_grid_subdirectory_filter(next, cx);
                                }))
                                .child(subdir_label),
                        )
                        .child(
                            div()
                                .id("grid-sort-cycle")
                                .max_w(px(140.0))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(palette.surface_card)
                                .border_1()
                                .border_color(palette.border)
                                .hover(|s| s.border_color(palette.accent))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(palette.text_primary)
                                .truncate()
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.grid.cycle_sort();
                                    if let Some(snap) = this.snapshot.clone() {
                                        this.grid.recompute(&snap);
                                    }
                                    cx.notify();
                                }))
                                .child(CatalogGridState::sort_label(app.grid.sort)),
                        )
                        .child(
                            div()
                                .id("toggle-lazy-load-evicted")
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(if app.grid.lazy_load_evicted {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .bg(if app.grid.lazy_load_evicted {
                                    palette.accent_subtle
                                } else {
                                    palette.surface_card
                                })
                                .border_1()
                                .border_color(if app.grid.lazy_load_evicted {
                                    palette.accent
                                } else {
                                    palette.border
                                })
                                .text_color(if app.grid.lazy_load_evicted {
                                    palette.accent
                                } else {
                                    palette.text_secondary
                                })
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.toggle_lazy_load_evicted(cx);
                                }))
                                .child(if app.grid.lazy_load_evicted {
                                    "☁ Lazy-load evicted: On"
                                } else {
                                    "☁ Lazy-load evicted"
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id("grid-density-minus")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(palette.surface_card)
                                        .border_1()
                                        .border_color(palette.border)
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(palette.text_secondary)
                                        .on_click(cx.listener(|this, _ev, _window, cx| {
                                            this.grid.density = (this.grid.density - 24.0)
                                                .clamp(MIN_CARD_WIDTH, MAX_CARD_WIDTH);
                                            cx.notify();
                                        }))
                                        .child("−"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child(format!("{:.0}px", app.grid.density)),
                                )
                                .child(
                                    div()
                                        .id("grid-density-plus")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(palette.surface_card)
                                        .border_1()
                                        .border_color(palette.border)
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(palette.text_secondary)
                                        .on_click(cx.listener(|this, _ev, _window, cx| {
                                            this.grid.density = (this.grid.density + 24.0)
                                                .clamp(MIN_CARD_WIDTH, MAX_CARD_WIDTH);
                                            cx.notify();
                                        }))
                                        .child("+"),
                                ),
                        ),
                ),
        )
        .child(status_pills)
}

#[allow(clippy::too_many_arguments)]
fn render_grid_card(
    row: &CatalogRow,
    pos: usize,
    card_height: f32,
    is_active: bool,
    is_selected: bool,
    cached: Option<Arc<CachedImage>>,
    palette: &ThemePalette,
    on_mouse_down: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let border_color = if is_active {
        palette.border_focus
    } else if is_selected {
        palette.accent
    } else {
        palette.border
    };
    let bg = if is_selected {
        palette.surface_selected
    } else {
        palette.surface_card
    };
    let (badge_text, badge_fg, badge_bg) = match row.review_state {
        ReviewState::HumanValidated => ("✓ Validated", palette.human_badge, palette.human_badge_bg),
        ReviewState::HumanCorrected => ("✎ Corrected", palette.human_badge, palette.human_badge_bg),
        ReviewState::None => match row.routing_tier {
            RoutingTier::ConfirmedSpecies => ("Confirmed", palette.confirmed, palette.confirmed_bg),
            RoutingTier::NeedsReview => ("Review", palette.review, palette.review_bg),
            RoutingTier::NoBirdDetected => {
                ("No Subject", palette.text_muted, palette.surface_sidebar)
            }
        },
    };
    let thumb_h = (card_height - 56.0).max(80.0);
    let species_label = if row.assigned_species.is_empty() {
        row.category.as_str().to_string()
    } else {
        row.assigned_species.replace('_', " ")
    };

    let thumb_el = if let Some(image) = cached {
        img(ImageSource::Render(Arc::clone(&image.render_image)))
            .w_full()
            .h(px(thumb_h))
            .object_fit(ObjectFit::Cover)
            .into_any_element()
    } else {
        div()
            .w_full()
            .h(px(thumb_h))
            .bg(palette.surface_sidebar)
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(palette.text_muted)
            .child(if row.is_evicted {
                "☁ Evicted".to_string()
            } else {
                row.original_stem.clone()
            })
            .into_any_element()
    };

    div()
        .id(SharedString::from(format!("grid-card-{pos}")))
        .h(px(card_height))
        .w_full()
        .rounded_md()
        .overflow_hidden()
        .bg(bg)
        .border_1()
        .border_color(border_color)
        .hover(|s| s.bg(palette.surface_card_hover))
        .cursor_pointer()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, on_mouse_down)
        .child(thumb_el)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .px_2()
                .py_1()
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text_primary)
                        .truncate()
                        .child(species_label),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(badge_bg)
                                .text_xs()
                                .text_color(badge_fg)
                                .truncate()
                                .child(badge_text),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(format!(
                                    "{:.0}%",
                                    (row.confidence * 100.0).clamp(0.0, 100.0)
                                )),
                        ),
                ),
        )
}

fn render_multi_selection_bar(
    count: usize,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let shadow_bg = if palette.is_dark {
        rgba(0x2C_2C_2E_F2)
    } else {
        rgba(0xFF_FF_FF_F5)
    };
    div()
        .absolute()
        .bottom(px(16.0))
        .left_0()
        .right_0()
        .flex()
        .flex_row()
        .justify_center()
        .child(
            div()
                .id("multi-selection-bar")
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(shadow_bg)
                .border_1()
                .border_color(palette.border_strong)
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text_primary)
                        .child(format!("{count} selected")),
                )
                .child(selection_btn(
                    "multi-clear-btn",
                    "Clear",
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.grid.clear_selection();
                        cx.notify();
                    }),
                ))
                .child(selection_btn(
                    "multi-validate-btn",
                    "Mark Validated",
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.validate_selected_bundles(cx);
                    }),
                ))
                .child(selection_btn(
                    "multi-correct-btn",
                    "Correct Selected…",
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.focus_species_autocomplete(cx);
                    }),
                ))
                .child(selection_btn(
                    "multi-location-btn",
                    "Set Location…",
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.set_active_view(crate::app::ActiveView::Locations, cx);
                    }),
                )),
        )
}

fn selection_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    palette: &ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id.into())
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(palette.surface_sidebar)
        .border_1()
        .border_color(palette.border)
        .hover(|s| s.border_color(palette.accent))
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text_primary)
        .on_click(on_click)
        .child(label.into())
}

fn cycle_option<T: PartialEq + Clone>(items: &[T], current: &Option<T>) -> Option<T> {
    if items.is_empty() {
        return None;
    }
    match current {
        None => Some(items[0].clone()),
        Some(cur) => {
            let idx = items.iter().position(|x| x == cur);
            match idx {
                Some(i) if i + 1 < items.len() => Some(items[i + 1].clone()),
                _ => None,
            }
        }
    }
}

/// Returns `true` when the virtual grid should request a thumbnail for a row.
///
/// Local rows are always requested. Evicted (`SF_DATALESS`) rows are only
/// requested automatically when `lazy_load_evicted` mode is enabled.
#[must_use]
pub const fn should_request_thumbnail(is_evicted: bool, lazy_load_evicted: bool) -> bool {
    !is_evicted || lazy_load_evicted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazy_load_evicted_defaults_to_false() {
        let state = CatalogGridState::default();
        assert!(!state.lazy_load_evicted);
    }

    #[test]
    fn should_request_thumbnail_honors_evicted_and_lazy_load_mode() {
        assert!(should_request_thumbnail(false, false));
        assert!(should_request_thumbnail(false, true));
        assert!(!should_request_thumbnail(true, false));
        assert!(should_request_thumbnail(true, true));
    }
}
