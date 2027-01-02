//! Secondary workspace views: `Species Tally`, `Review Diff`, `Locations`, and `Evicted Files`.
//!
//! Pure-UI presentation and local interaction state only. All SQLite access, reclassification
//! previewing, location resolution, parent-rollup write-through, and cloud hydration execute
//! through `avicull` core services coordinated by [`AvicullApp`].

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use avicull::catalog::service::{CatalogRow, CatalogSnapshot, SpeciesTallyEntry};
use avicull::location::resolver::ResolvedLocation;
use avicull::organizer::reclassify::ReclassifyDiffRow;
use avicull::storage::cloud::HydrationStats;
use avicull::types::{AssetCategory, RoutingTier};
use gpui::{div, img, prelude::*, px, Context, FontWeight, ImageSource, ObjectFit, SharedString};

use crate::app::{ActiveView, AvicullApp};
use crate::theme::ThemePalette;

/// Sort mode for the Species Tally sidebar list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpeciesTallySort {
    #[default]
    Count,
    Name,
}

/// Detail projection for a selected species inside [`SpeciesTallyState`].
#[derive(Debug, Clone, Default)]
pub struct SpeciesDetail {
    pub locations: Vec<String>,
    pub sample_row_indices: Vec<usize>,
}

/// UI state for the `Species Tally` view.
#[derive(Debug, Clone, Default)]
pub struct SpeciesTallyState {
    pub query: String,
    pub query_focused: bool,
    pub sort: SpeciesTallySort,
    pub category_filter: Option<AssetCategory>,
    pub selected_slug: Option<String>,
}

impl SpeciesTallyState {
    /// Returns unique categories present in `snap.species_tally()`, sorted by display label.
    #[must_use]
    pub fn available_categories(&self, snap: &CatalogSnapshot) -> Vec<AssetCategory> {
        let mut seen = BTreeSet::new();
        let mut cats = Vec::new();
        for entry in snap.species_tally() {
            let key = entry.category.as_str().to_string();
            if seen.insert(key) {
                cats.push(entry.category);
            }
        }
        cats.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        cats
    }

    /// Returns filtered and sorted species tally entries derived from `snap`.
    #[must_use]
    pub fn filtered_entries(&self, snap: &CatalogSnapshot) -> Vec<SpeciesTallyEntry> {
        let needle = self.query.trim().to_lowercase();
        let mut entries: Vec<SpeciesTallyEntry> = snap
            .species_tally()
            .into_iter()
            .filter(|entry| {
                self.category_filter
                    .as_ref()
                    .is_none_or(|cat| &entry.category == cat)
            })
            .filter(|entry| {
                if needle.is_empty() {
                    return true;
                }
                entry.species.to_lowercase().contains(&needle)
                    || entry.slug.to_lowercase().contains(&needle)
                    || entry.category.as_str().to_lowercase().contains(&needle)
            })
            .collect();

        match self.sort {
            SpeciesTallySort::Count => entries.sort_by(|a, b| {
                b.count
                    .cmp(&a.count)
                    .then_with(|| a.species.cmp(&b.species))
            }),
            SpeciesTallySort::Name => entries.sort_by(|a, b| {
                a.species
                    .to_lowercase()
                    .cmp(&b.species.to_lowercase())
                    .then_with(|| b.count.cmp(&a.count))
            }),
        }
        entries
    }

    /// Collects observed locations and up to 6 sample row indices for `entry`.
    #[must_use]
    pub fn detail_for(&self, snap: &CatalogSnapshot, entry: &SpeciesTallyEntry) -> SpeciesDetail {
        let mut locations = BTreeSet::new();
        let mut sample_row_indices = Vec::new();
        let target_species = entry.species.to_lowercase();

        for (idx, row) in snap.rows.iter().enumerate() {
            if row.category != entry.category
                || row.assigned_species.to_lowercase() != target_species
            {
                continue;
            }
            if let Some(loc) = row.location_name.as_deref() {
                let trimmed = loc.trim();
                if !trimmed.is_empty() {
                    locations.insert(trimmed.to_string());
                }
            }
            if sample_row_indices.len() < 6 {
                sample_row_indices.push(idx);
            }
        }

        SpeciesDetail {
            locations: locations.into_iter().collect(),
            sample_row_indices,
        }
    }
}

/// Summary metrics for [`ReviewDiffState`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReviewDiffSummary {
    pub total: usize,
    pub changed: usize,
    pub preserved_human: usize,
    pub no_embedding: usize,
    pub selected_to_apply: usize,
}

/// UI state for the non-mutating `Review Diff` preview view.
#[derive(Debug, Clone, Default)]
pub struct ReviewDiffState {
    pub rows: Vec<ReclassifyDiffRow>,
    pub selected_to_apply: HashSet<String>,
    pub is_loading: bool,
    pub is_applying: bool,
    pub error: Option<String>,
    pub only_changed: bool,
    pub stale: bool,
}

impl ReviewDiffState {
    /// Returns `true` when `row` is eligible to be applied by the user.
    #[must_use]
    pub const fn is_row_selectable(row: &ReclassifyDiffRow) -> bool {
        row.changed && !row.is_human_reviewed && !row.missing_embedding
    }

    /// Selects every eligible changed row to be taken on apply.
    pub fn take_all(&mut self) {
        self.selected_to_apply = self
            .rows
            .iter()
            .filter(|r| Self::is_row_selectable(r))
            .map(|r| r.bundle_id.clone())
            .collect();
    }

    /// Clears all selected rows (keep current assignments).
    pub fn keep_all(&mut self) {
        self.selected_to_apply.clear();
    }

    /// Toggles selection for `bundle_id` if and only if the row is eligible for apply.
    pub fn toggle_row(&mut self, bundle_id: &str) {
        let selectable = self
            .rows
            .iter()
            .find(|r| r.bundle_id == bundle_id)
            .is_some_and(Self::is_row_selectable);
        if !selectable {
            return;
        }
        if !self.selected_to_apply.remove(bundle_id) {
            self.selected_to_apply.insert(bundle_id.to_string());
        }
    }

    /// Returns references to rows currently toggled to `Take`.
    #[must_use]
    pub fn selected_rows(&self) -> Vec<&ReclassifyDiffRow> {
        self.rows
            .iter()
            .filter(|r| Self::is_row_selectable(r) && self.selected_to_apply.contains(&r.bundle_id))
            .collect()
    }

    /// Returns rows visible under the current filter toggle.
    #[must_use]
    pub fn visible_rows(&self) -> Vec<&ReclassifyDiffRow> {
        self.rows
            .iter()
            .filter(|r| {
                !self.only_changed || r.changed || r.is_human_reviewed || r.missing_embedding
            })
            .collect()
    }

    /// Computes summary badge counts across all previewed rows.
    #[must_use]
    pub fn summary_counts(&self) -> ReviewDiffSummary {
        let mut s = ReviewDiffSummary {
            total: self.rows.len(),
            selected_to_apply: self.selected_to_apply.len(),
            ..ReviewDiffSummary::default()
        };
        for row in &self.rows {
            if row.is_human_reviewed {
                s.preserved_human += 1;
            }
            if row.missing_embedding {
                s.no_embedding += 1;
            }
            if row.changed {
                s.changed += 1;
            }
        }
        s
    }
}

/// Active tab inside the `Locations` view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LocationTab {
    #[default]
    Target,
    BulkSubdirectories,
}

/// Scope selector for the primary tab of the `Locations` view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LocationTargetScope {
    #[default]
    WholeTrip,
    SelectedBundle,
    SelectedMultiple,
}

/// UI state for the `Locations` override view.
#[derive(Debug, Clone, Default)]
pub struct LocationsState {
    pub tab: LocationTab,
    pub target_scope: LocationTargetScope,
    pub input: String,
    pub input_focused: bool,
    pub subdir_inputs: HashMap<String, String>,
    pub active_subdir_input: Option<String>,
    pub resolved_preview: Option<ResolvedLocation>,
    pub status_message: Option<String>,
    pub error: Option<String>,
    pub is_applying: bool,
}

/// UI state for the `Evicted Files` hydration view.
#[derive(Debug, Clone, Default)]
pub struct EvictedFilesState {
    pub selected_bundle_ids: HashSet<String>,
    pub last_stats: Option<HydrationStats>,
    pub error: Option<String>,
    pub is_hydrating: bool,
}

impl EvictedFilesState {
    /// Returns all snapshot rows currently flagged cloud-evicted (`SF_DATALESS`).
    #[must_use]
    pub fn evicted_rows<'a>(&self, snap: &'a CatalogSnapshot) -> Vec<&'a CatalogRow> {
        snap.evicted_indices()
            .into_iter()
            .filter_map(|idx| snap.rows.get(idx))
            .collect()
    }

    /// Toggles selection for an evicted bundle ID.
    pub fn toggle_selected(&mut self, bundle_id: &str) {
        if !self.selected_bundle_ids.remove(bundle_id) {
            self.selected_bundle_ids.insert(bundle_id.to_string());
        }
    }

    /// Selects every evicted bundle ID in `snap`.
    pub fn select_all(&mut self, snap: &CatalogSnapshot) {
        self.selected_bundle_ids = self
            .evicted_rows(snap)
            .into_iter()
            .map(|r| r.bundle_id.clone())
            .collect();
    }

    /// Clears all selected evicted bundle IDs.
    pub fn clear_selection(&mut self) {
        self.selected_bundle_ids.clear();
    }

    /// Resolves selected (or all, when `bundle_ids` is `None`) evicted file paths.
    #[must_use]
    pub fn paths_for(&self, snap: &CatalogSnapshot, bundle_ids: Option<&[String]>) -> Vec<PathBuf> {
        self.evicted_rows(snap)
            .into_iter()
            .filter(|row| match bundle_ids {
                Some(ids) => ids.iter().any(|id| id == &row.bundle_id),
                None => true,
            })
            .map(|row| row.active_primary_path().to_path_buf())
            .collect()
    }
}

/// Renders the `Species Tally` view with searchable sidebar, sort/category controls, and detail panel.
pub fn render_species_tally_view(
    app: &AvicullApp,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let Some(snap) = app.snapshot.as_ref() else {
        return empty_archive_prompt("Species Tally", palette, cx).into_any_element();
    };

    let entries = app.species_tally.filtered_entries(snap);
    let categories = app.species_tally.available_categories(snap);
    let selected_entry = app
        .species_tally
        .selected_slug
        .as_deref()
        .and_then(|slug| entries.iter().find(|e| e.slug == slug))
        .or_else(|| entries.first())
        .cloned();

    let mut sidebar_list = div().flex().flex_col().gap_1();
    if entries.is_empty() {
        sidebar_list = sidebar_list.child(
            div()
                .p_3()
                .text_xs()
                .text_color(palette.text_muted)
                .child("No matching species."),
        );
    } else {
        for (idx, entry) in entries.iter().enumerate() {
            let is_selected = selected_entry
                .as_ref()
                .is_some_and(|s| s.slug == entry.slug && s.category == entry.category);
            let slug = entry.slug.clone();
            sidebar_list = sidebar_list.child(
                div()
                    .id(SharedString::from(format!("tally-row-{idx}")))
                    .px_2p5()
                    .py_2()
                    .rounded_md()
                    .bg(if is_selected {
                        palette.surface_selected
                    } else {
                        palette.surface_card
                    })
                    .border_1()
                    .border_color(if is_selected {
                        palette.accent
                    } else {
                        palette.border
                    })
                    .hover(|s| s.bg(palette.surface_card_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.species_tally.selected_slug = Some(slug.clone());
                        cx.notify();
                    }))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(palette.text_primary)
                                    .truncate()
                                    .child(entry.species.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(entry.category.as_str().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(palette.surface_sidebar)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.text_secondary)
                            .child(format!("{}", entry.count)),
                    ),
            );
        }
    }

    let mut cat_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap_1()
        .child(pill_button(
            "tally-cat-all",
            "All",
            app.species_tally.category_filter.is_none(),
            palette,
            cx.listener(|this, _ev, _window, cx| {
                this.species_tally.category_filter = None;
                cx.notify();
            }),
        ));
    for cat in categories {
        let is_active = app.species_tally.category_filter.as_ref() == Some(&cat);
        let label = cat.as_str().to_string();
        let slug = label.to_lowercase();
        let click_cat = cat.clone();
        cat_pills = cat_pills.child(pill_button(
            format!("tally-cat-{slug}"),
            label,
            is_active,
            palette,
            cx.listener(move |this, _ev, _window, cx| {
                this.species_tally.category_filter = Some(click_cat.clone());
                cx.notify();
            }),
        ));
    }

    let detail_panel =
        if let Some(entry) = selected_entry {
            let detail = app.species_tally.detail_for(snap, &entry);
            let jump_species = entry.species.clone();
            let mut samples_row = div().flex().flex_row().flex_wrap().gap_2();
            for &row_idx in &detail.sample_row_indices {
                if let Some(row) = snap.rows.get(row_idx) {
                    let key = format!("grid:{}", row.bundle_id);
                    let cached = app.grid_cache.get(&key);
                    if cached.is_none() && row.is_local {
                        app.grid_cache.request(
                            key,
                            row.clone(),
                            snap.archive_root.clone(),
                            false,
                            app.grid.viewport_generation,
                        );
                    }
                    let thumb = if let Some(cached_img) = cached {
                        img(ImageSource::Render(std::sync::Arc::clone(
                            &cached_img.render_image,
                        )))
                        .w(px(120.0))
                        .h(px(88.0))
                        .rounded_md()
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                    } else {
                        div()
                            .w(px(120.0))
                            .h(px(88.0))
                            .rounded_md()
                            .bg(palette.surface_sidebar)
                            .border_1()
                            .border_color(palette.border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child(row.original_stem.clone())
                            .into_any_element()
                    };
                    samples_row = samples_row.child(thumb);
                }
            }

            div()
                .id("tally-detail-scroll")
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_y_scroll()
                .p_5()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(palette.text_primary)
                                        .child(entry.species.clone()),
                                )
                                .child(div().text_xs().text_color(palette.text_muted).child(
                                    format!("{} · {}", entry.category.as_str(), entry.slug),
                                )),
                        )
                        .child(
                            div()
                                .id("tally-jump-to-grid")
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .bg(palette.accent)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(gpui::rgb(0xFF_FF_FF))
                                .cursor_pointer()
                                .hover(|s| s.bg(palette.accent_hover))
                                .on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.jump_to_species_in_grid(&jump_species, cx);
                                }))
                                .child("Filter in Catalog Grid →"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_3()
                        .child(metric_card(
                            "Total",
                            entry.count,
                            palette.text_primary,
                            palette,
                        ))
                        .child(metric_card(
                            "Confirmed",
                            entry.confirmed_count,
                            palette.confirmed,
                            palette,
                        ))
                        .child(metric_card(
                            "Needs Review",
                            entry.needs_review_count,
                            palette.review,
                            palette,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text_secondary)
                                .child("Observed Locations"),
                        )
                        .child(if detail.locations.is_empty() {
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child("No resolved locations recorded for this species.")
                                .into_any_element()
                        } else {
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap_1p5()
                                .children(detail.locations.into_iter().map(|loc| {
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(palette.surface_card)
                                        .border_1()
                                        .border_color(palette.border)
                                        .text_xs()
                                        .text_color(palette.text_secondary)
                                        .child(loc)
                                }))
                                .into_any_element()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text_secondary)
                                .child("Sample Frames"),
                        )
                        .child(samples_row),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("Select a species to inspect counts, locations, and sample frames.")
                .into_any_element()
        };

    div()
        .id("species-tally-view")
        .size_full()
        .flex()
        .flex_row()
        .overflow_hidden()
        .bg(palette.surface_base)
        .child(
            div()
                .w(px(290.0))
                .flex_shrink_0()
                .h_full()
                .p_3()
                .bg(palette.surface_sidebar)
                .border_r_1()
                .border_color(palette.border)
                .flex()
                .flex_col()
                .gap_2p5()
                .overflow_hidden()
                .child(
                    div()
                        .id("tally-search-box")
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(palette.surface_card)
                        .border_1()
                        .border_color(if app.species_tally.query_focused {
                            palette.border_focus
                        } else {
                            palette.border
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.species_tally.query_focused = true;
                            cx.notify();
                        }))
                        .text_xs()
                        .text_color(if app.species_tally.query.is_empty() {
                            palette.text_muted
                        } else {
                            palette.text_primary
                        })
                        .child(if app.species_tally.query.is_empty() {
                            "Search species…".to_string()
                        } else {
                            app.species_tally.query.clone()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_1()
                        .child(pill_button(
                            "tally-sort-count",
                            "Sort: Count",
                            app.species_tally.sort == SpeciesTallySort::Count,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.species_tally.sort = SpeciesTallySort::Count;
                                cx.notify();
                            }),
                        ))
                        .child(pill_button(
                            "tally-sort-name",
                            "Sort: Name",
                            app.species_tally.sort == SpeciesTallySort::Name,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.species_tally.sort = SpeciesTallySort::Name;
                                cx.notify();
                            }),
                        )),
                )
                .child(cat_pills)
                .child(
                    div()
                        .id("tally-sidebar-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(sidebar_list),
                ),
        )
        .child(detail_panel)
        .into_any_element()
}

/// Renders the non-mutating `Review Diff` preview view.
pub fn render_review_diff_view(
    app: &AvicullApp,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    if app.snapshot.is_none() {
        return empty_archive_prompt("Review Diff", palette, cx).into_any_element();
    }

    let summary = app.review_diff.summary_counts();
    let visible = app.review_diff.visible_rows();
    let stale = app.review_diff.stale;

    let mut table = div().flex().flex_col().gap_1();
    if app.review_diff.is_loading {
        table = table.child(
            div()
                .p_6()
                .text_sm()
                .text_color(palette.text_secondary)
                .child("Computing non-mutating reclassification preview…"),
        );
    } else if app.review_diff.rows.is_empty() {
        table = table.child(
            div()
                .p_6()
                .text_sm()
                .text_color(palette.text_muted)
                .child("No preview loaded yet. Click 'Run Preview' to compare current vs. proposed assignments without modifying SQLite."),
        );
    } else {
        for (idx, row) in visible.iter().enumerate() {
            let selectable = !stale && ReviewDiffState::is_row_selectable(row);
            let is_taken = app.review_diff.selected_to_apply.contains(&row.bundle_id);
            let bid = row.bundle_id.clone();

            let badge_el = if row.is_human_reviewed {
                Some(status_badge(
                    "Human-Reviewed · Preserved",
                    palette.human_badge,
                    palette.human_badge_bg,
                ))
            } else if row.missing_embedding {
                Some(status_badge(
                    "No Embedding",
                    palette.review,
                    palette.review_bg,
                ))
            } else if row.changed {
                Some(status_badge(
                    if is_taken {
                        "Take Proposed"
                    } else {
                        "Keep Current"
                    },
                    if is_taken {
                        palette.confirmed
                    } else {
                        palette.text_secondary
                    },
                    if is_taken {
                        palette.confirmed_bg
                    } else {
                        palette.surface_sidebar
                    },
                ))
            } else {
                Some(status_badge(
                    "Unchanged",
                    palette.text_muted,
                    palette.surface_sidebar,
                ))
            };

            table = table.child(
                div()
                    .id(SharedString::from(format!("diff-row-{idx}")))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(if is_taken {
                        palette.surface_selected
                    } else {
                        palette.surface_card
                    })
                    .border_1()
                    .border_color(if is_taken {
                        palette.accent
                    } else {
                        palette.border
                    })
                    .when(selectable, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(palette.surface_card_hover))
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                this.review_diff.toggle_row(&bid);
                                cx.notify();
                            }))
                    })
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .w(px(160.0))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.text_primary)
                            .truncate()
                            .child(row.original_stem.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(palette.text_secondary)
                            .truncate()
                            .child(format!(
                                "{} ({:.0}%)",
                                row.current_species_slug.replace('_', " "),
                                row.current_confidence * 100.0
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_weight(if row.changed {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if row.changed {
                                palette.accent
                            } else {
                                palette.text_muted
                            })
                            .truncate()
                            .child(format!(
                                "→ {} ({:.0}%)",
                                row.proposed_species_slug.replace('_', " "),
                                row.proposed_confidence * 100.0
                            )),
                    )
                    .when_some(badge_el, |el, badge| el.child(badge)),
            );
        }
    }

    div()
        .id("review-diff-view")
        .size_full()
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .bg(palette.surface_base)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text_primary)
                                .child("Review Diff (Non-Mutating Preview)"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(format!(
                                    "{} total · {} changed · {} human-preserved · {} no embedding · {} selected",
                                    summary.total,
                                    summary.changed,
                                    summary.preserved_human,
                                    summary.no_embedding,
                                    summary.selected_to_apply
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .child(action_button(
                            "diff-run-preview",
                            "Run Preview",
                            false,
                            !app.review_diff.is_loading,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.load_review_diff_preview(cx);
                            }),
                        ))
                        .child(action_button(
                            "diff-take-all",
                            "Take All",
                            false,
                            !app.review_diff.rows.is_empty() && !stale,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.review_diff.take_all();
                                cx.notify();
                            }),
                        ))
                        .child(action_button(
                            "diff-keep-all",
                            "Keep All",
                            false,
                            !app.review_diff.selected_to_apply.is_empty(),
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.review_diff.keep_all();
                                cx.notify();
                            }),
                        ))
                        .child(action_button(
                            "diff-apply-selected",
                            format!("Apply Selected Changes ({})", summary.selected_to_apply),
                            true,
                            summary.selected_to_apply > 0 && !app.review_diff.is_applying,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.apply_review_diff_selected(cx);
                            }),
                        )),
                ),
        )
        .when(stale, |el| {
            el.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(palette.review_bg)
                    .text_xs()
                    .text_color(palette.review)
                    .child(
                        "Preview is stale after newer edits — click Run Preview to refresh before taking changes.",
                    ),
            )
        })
        .when_some(app.review_diff.error.clone(), |el, err| {
            el.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(palette.error_bg)
                    .text_xs()
                    .text_color(palette.error)
                    .child(err),
            )
        })
        .child(
            div()
                .id("review-diff-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(table),
        )
        .into_any_element()
}

/// Renders the `Locations` override view with Single/Selection/Whole-Trip and Bulk Subdirectory tabs.
pub fn render_locations_view(
    app: &AvicullApp,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let Some(snap) = app.snapshot.as_ref() else {
        return empty_archive_prompt("Locations", palette, cx).into_any_element();
    };

    let selected_count = app.grid.selected_bundle_ids.len();
    let trip_name = snap
        .archive_root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Archive")
        .to_string();

    let body = match app.locations.tab {
        LocationTab::Target => {
            let scope_row = div()
                .flex()
                .flex_row()
                .gap_1p5()
                .child(pill_button(
                    "loc-scope-trip",
                    format!("Whole Trip ({trip_name})"),
                    app.locations.target_scope == LocationTargetScope::WholeTrip,
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.locations.target_scope = LocationTargetScope::WholeTrip;
                        cx.notify();
                    }),
                ))
                .child(pill_button(
                    "loc-scope-single",
                    "Active Photo",
                    app.locations.target_scope == LocationTargetScope::SelectedBundle,
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.locations.target_scope = LocationTargetScope::SelectedBundle;
                        cx.notify();
                    }),
                ))
                .child(pill_button(
                    "loc-scope-multi",
                    format!("Selection ({selected_count})"),
                    app.locations.target_scope == LocationTargetScope::SelectedMultiple,
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.locations.target_scope = LocationTargetScope::SelectedMultiple;
                        cx.notify();
                    }),
                ));

            let input_val = app.locations.input.clone();
            div()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded_lg()
                .bg(palette.surface_card)
                .border_1()
                .border_color(palette.border)
                .child(scope_row)
                .child(
                    div()
                        .id("loc-main-input")
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(palette.surface_base)
                        .border_1()
                        .border_color(if app.locations.input_focused {
                            palette.border_focus
                        } else {
                            palette.border
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.locations.input_focused = true;
                            this.locations.active_subdir_input = None;
                            cx.notify();
                        }))
                        .text_xs()
                        .text_color(if input_val.is_empty() {
                            palette.text_muted
                        } else {
                            palette.text_primary
                        })
                        .child(if input_val.is_empty() {
                            "Place name, lat, lon, DMS, or Google Maps URL…".to_string()
                        } else {
                            input_val
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(action_button(
                            "loc-apply-btn",
                            if app.locations.is_applying {
                                "Applying…"
                            } else {
                                "Apply Location"
                            },
                            true,
                            !app.locations.input.trim().is_empty() && !app.locations.is_applying,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                let q = this.locations.input.clone();
                                this.apply_location_from_current_scope(q, cx);
                            }),
                        ))
                        .child(action_button(
                            "loc-preview-reclassify",
                            "Preview Reclassify →",
                            false,
                            true,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.set_active_view(ActiveView::ReviewDiff, cx);
                                this.load_review_diff_preview(cx);
                            }),
                        )),
                )
                .when_some(app.locations.resolved_preview.clone(), |el, loc| {
                    el.child(div().text_xs().text_color(palette.confirmed).child(format!(
                        "Resolved: {} ({:.4}, {:.4}) [{}]",
                        loc.name, loc.latitude, loc.longitude, loc.source
                    )))
                })
                .into_any_element()
        }
        LocationTab::BulkSubdirectories => {
            let mut list = div().flex().flex_col().gap_2();
            if snap.directories.is_empty() {
                list = list.child(
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("No subdirectories discovered in this archive."),
                );
            } else {
                for (idx, subdir) in snap.directories.iter().enumerate() {
                    let current_loc = snap
                        .directory_locations
                        .get(subdir)
                        .map_or("Unset", |l| l.name.as_str())
                        .to_string();
                    let draft = app
                        .locations
                        .subdir_inputs
                        .get(subdir)
                        .cloned()
                        .unwrap_or_default();
                    let is_focused = app.locations.active_subdir_input.as_deref() == Some(subdir);
                    let focus_key = subdir.clone();
                    let apply_key = subdir.clone();
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("loc-subdir-row-{idx}")))
                            .p_2p5()
                            .rounded_md()
                            .bg(palette.surface_card)
                            .border_1()
                            .border_color(palette.border)
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .w(px(200.0))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(palette.text_primary)
                                            .truncate()
                                            .child(subdir.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(palette.text_muted)
                                            .truncate()
                                            .child(current_loc),
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("loc-subdir-input-{idx}")))
                                    .flex_1()
                                    .min_w_0()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .bg(palette.surface_base)
                                    .border_1()
                                    .border_color(if is_focused {
                                        palette.border_focus
                                    } else {
                                        palette.border
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                                        this.locations.input_focused = false;
                                        this.locations.active_subdir_input =
                                            Some(focus_key.clone());
                                        cx.notify();
                                    }))
                                    .text_xs()
                                    .text_color(if draft.is_empty() {
                                        palette.text_muted
                                    } else {
                                        palette.text_primary
                                    })
                                    .child(if draft.is_empty() {
                                        "Place name or lat, lon…".to_string()
                                    } else {
                                        draft.clone()
                                    }),
                            )
                            .child(action_button(
                                format!("loc-subdir-apply-{idx}"),
                                "Apply",
                                true,
                                !draft.trim().is_empty() && !app.locations.is_applying,
                                palette,
                                cx.listener(move |this, _ev, _window, cx| {
                                    let q = this
                                        .locations
                                        .subdir_inputs
                                        .get(&apply_key)
                                        .cloned()
                                        .unwrap_or_default();
                                    this.apply_location_override(apply_key.clone(), None, q, cx);
                                }),
                            )),
                    );
                }
            }
            list.into_any_element()
        }
    };

    div()
        .id("locations-view")
        .size_full()
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .bg(palette.surface_base)
        .overflow_hidden()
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
                        .items_center()
                        .gap_2()
                        .child(pill_button(
                            "loc-back-btn",
                            "← Back",
                            false,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.set_active_view(ActiveView::CatalogGrid, cx);
                            }),
                        ))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text_primary)
                                .child("Locations"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_1p5()
                        .child(pill_button(
                            "loc-tab-target",
                            "Single / Selection / Whole-Trip",
                            app.locations.tab == LocationTab::Target,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.locations.tab = LocationTab::Target;
                                this.locations.input_focused = false;
                                this.locations.active_subdir_input = None;
                                cx.notify();
                            }),
                        ))
                        .child(pill_button(
                            "loc-tab-bulk",
                            "Bulk Subdirectory Overrides",
                            app.locations.tab == LocationTab::BulkSubdirectories,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.locations.tab = LocationTab::BulkSubdirectories;
                                this.locations.input_focused = false;
                                this.locations.active_subdir_input = None;
                                cx.notify();
                            }),
                        )),
                ),
        )
        .when_some(app.locations.error.clone(), |el, err| {
            el.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(palette.error_bg)
                    .text_xs()
                    .text_color(palette.error)
                    .child(err),
            )
        })
        .when_some(app.locations.status_message.clone(), |el, msg| {
            el.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(palette.confirmed_bg)
                    .text_xs()
                    .text_color(palette.confirmed)
                    .child(msg),
            )
        })
        .child(
            div()
                .id("locations-body-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}

/// Renders the `Evicted Files` cloud hydration view.
pub fn render_evicted_files_view(
    app: &AvicullApp,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let Some(snap) = app.snapshot.as_ref() else {
        return empty_archive_prompt("Evicted Files", palette, cx).into_any_element();
    };

    let evicted = app.evicted.evicted_rows(snap);
    let selected_count = app.evicted.selected_bundle_ids.len();

    let mut list = div().flex().flex_col().gap_1();
    if evicted.is_empty() {
        list =
            list.child(div().p_6().text_sm().text_color(palette.confirmed).child(
                "All archive files are materialized locally (0 SF_DATALESS evicted files).",
            ));
    } else {
        for (idx, row) in evicted.iter().enumerate() {
            let is_selected = app.evicted.selected_bundle_ids.contains(&row.bundle_id);
            let bid = row.bundle_id.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("evicted-row-{idx}")))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(if is_selected {
                        palette.surface_selected
                    } else {
                        palette.surface_card
                    })
                    .border_1()
                    .border_color(if is_selected {
                        palette.accent
                    } else {
                        palette.border
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.evicted.toggle_selected(&bid);
                        cx.notify();
                    }))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(palette.text_primary)
                            .truncate()
                            .child(row.active_primary_path().display().to_string()),
                    )
                    .child(status_badge(
                        if row.routing_tier == RoutingTier::NeedsReview {
                            "Evicted · Needs Review"
                        } else {
                            "SF_DATALESS"
                        },
                        palette.error,
                        palette.error_bg,
                    )),
            );
        }
    }

    div()
        .id("evicted-files-view")
        .size_full()
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .bg(palette.surface_base)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text_primary)
                                .child("Evicted Files (Cloud Placeholders)"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(format!(
                                    "{} evicted · {} selected",
                                    evicted.len(),
                                    selected_count
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_1p5()
                        .child(action_button(
                            "evicted-hydrate-selected",
                            format!("Hydrate Selected ({selected_count})"),
                            true,
                            selected_count > 0 && !app.evicted.is_hydrating,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                let ids: Vec<String> =
                                    this.evicted.selected_bundle_ids.iter().cloned().collect();
                                this.start_hydrate_evicted(Some(ids), cx);
                            }),
                        ))
                        .child(action_button(
                            "evicted-hydrate-all",
                            format!("Hydrate All ({})", evicted.len()),
                            true,
                            !evicted.is_empty() && !app.evicted.is_hydrating,
                            palette,
                            cx.listener(|this, _ev, _window, cx| {
                                this.start_hydrate_evicted(None, cx);
                            }),
                        )),
                ),
        )
        .when_some(app.evicted.last_stats.clone(), |el, stats| {
            el.child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(if stats.cancelled {
                        palette.review_bg
                    } else if stats.failed > 0 {
                        palette.error_bg
                    } else {
                        palette.confirmed_bg
                    })
                    .text_xs()
                    .text_color(if stats.cancelled {
                        palette.review
                    } else if stats.failed > 0 {
                        palette.error
                    } else {
                        palette.confirmed
                    })
                    .child(format!(
                        "Last hydration: {} hydrated, {} skipped, {} failed{}",
                        stats.hydrated,
                        stats.skipped,
                        stats.failed,
                        if stats.cancelled { " (cancelled)" } else { "" }
                    )),
            )
        })
        .child(
            div()
                .id("evicted-list-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(list),
        )
        .into_any_element()
}

fn empty_archive_prompt(
    title: &'static str,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text_primary)
                .child(title),
        )
        .child(
            div()
                .text_xs()
                .text_color(palette.text_muted)
                .child("Open an archive folder first to inspect this view."),
        )
        .child(action_button(
            "secondary-open-folder",
            "Open Folder…",
            true,
            true,
            palette,
            cx.listener(|this, _ev, _window, cx| {
                this.prompt_open_folder(cx);
            }),
        ))
}

fn metric_card(
    label: &'static str,
    value: usize,
    value_color: gpui::Hsla,
    palette: &ThemePalette,
) -> impl IntoElement {
    div()
        .flex_1()
        .p_3()
        .rounded_md()
        .bg(palette.surface_card)
        .border_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .gap_0p5()
        .child(div().text_xs().text_color(palette.text_muted).child(label))
        .child(
            div()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(value_color)
                .child(format!("{value}")),
        )
}

fn status_badge(label: &'static str, fg: gpui::Hsla, bg: gpui::Hsla) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(bg)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(label)
}

fn pill_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    palette: &ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let id = id.into();
    let selector = id.to_string();
    div()
        .id(id)
        .debug_selector(move || selector)
        .px_2p5()
        .py_1()
        .rounded_full()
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
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active {
            palette.accent
        } else {
            palette.text_secondary
        })
        .cursor_pointer()
        .on_click(on_click)
        .child(label.into())
}

fn action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    palette: &ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let el = div()
        .id(id.into())
        .flex_shrink_0()
        .px_3()
        .py_1p5()
        .rounded_md()
        .bg(if !enabled {
            palette.surface_sidebar
        } else if primary {
            palette.accent
        } else {
            palette.surface_card
        })
        .border_1()
        .border_color(if !enabled {
            palette.border
        } else if primary {
            palette.accent
        } else {
            palette.border
        })
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if !enabled {
            palette.text_muted
        } else if primary {
            gpui::rgb(0xFF_FF_FF).into()
        } else {
            palette.text_primary
        })
        .child(label.into());
    if enabled {
        let hover_bg = if primary {
            palette.accent_hover
        } else {
            palette.surface_card_hover
        };
        el.cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(on_click)
    } else {
        el.cursor_default()
    }
}
