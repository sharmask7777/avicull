//! Collapsible right rapid-curation inspector drawer.

use std::sync::Arc;

use avicull::catalog::service::CatalogRow;
use avicull::organizer::taxonomy_search::{TaxonomyIndex, TaxonomyMatch};
use avicull::types::AssetCategory;
use gpui::{div, img, prelude::*, px, Context, FontWeight, ImageSource, ObjectFit, SharedString};

use crate::app::{ActiveView, AvicullApp};
use crate::theme::ThemePalette;

const INSPECTOR_CATEGORIES: &[AssetCategory] = &[
    AssetCategory::Bird,
    AssetCategory::Mammalia,
    AssetCategory::Reptilia,
    AssetCategory::Amphibia,
    AssetCategory::Insecta,
    AssetCategory::Scenery,
    AssetCategory::NoSubjectDetected,
];

const MAX_SUGGESTIONS: usize = 6;

/// Interactive state for the right rapid-curation inspector.
#[derive(Debug, Clone)]
pub struct InspectorState {
    pub propagate_burst: bool,
    pub species_query: String,
    pub species_input_focused: bool,
    pub species_category: AssetCategory,
    pub suggestion_cursor: usize,
    pub taxonomy_suggestions: Vec<TaxonomyMatch>,
}

impl Default for InspectorState {
    fn default() -> Self {
        Self {
            propagate_burst: false,
            species_query: String::new(),
            species_input_focused: false,
            species_category: AssetCategory::Bird,
            suggestion_cursor: 0,
            taxonomy_suggestions: Vec::new(),
        }
    }
}

impl InspectorState {
    /// Toggles burst propagation and returns the new state.
    pub fn toggle_propagate_burst(&mut self) -> bool {
        self.propagate_burst = !self.propagate_burst;
        self.propagate_burst
    }

    /// Focuses the species autocomplete input, defaulting category to the active row's category.
    pub fn focus_species_input(
        &mut self,
        row: Option<&CatalogRow>,
        taxonomy: Option<&TaxonomyIndex>,
    ) {
        if let Some(r) = row {
            self.species_category = r.category.clone();
        }
        self.species_query.clear();
        self.species_input_focused = true;
        self.suggestion_cursor = 0;
        self.refresh_suggestions(taxonomy);
    }

    /// Blurs the species autocomplete input without clearing its text.
    pub fn blur_species_input(&mut self) {
        self.species_input_focused = false;
    }

    /// Updates the autocomplete query and recomputes fuzzy taxonomy suggestions.
    pub fn set_query(&mut self, query: String, taxonomy: Option<&TaxonomyIndex>) {
        self.species_query = query;
        self.suggestion_cursor = 0;
        self.refresh_suggestions(taxonomy);
    }

    /// Recomputes [`Self::taxonomy_suggestions`] from `taxonomy`.
    pub fn refresh_suggestions(&mut self, taxonomy: Option<&TaxonomyIndex>) {
        let Some(index) = taxonomy else {
            self.taxonomy_suggestions.clear();
            return;
        };
        if self.species_query.trim().is_empty() {
            self.taxonomy_suggestions.clear();
            return;
        }
        self.taxonomy_suggestions = index.search(&self.species_query, None, MAX_SUGGESTIONS);
        if self.suggestion_cursor >= self.taxonomy_suggestions.len() {
            self.suggestion_cursor = 0;
        }
    }

    /// Returns the highlighted taxonomy suggestion, if any.
    #[must_use]
    pub fn selected_suggestion(&self) -> Option<&TaxonomyMatch> {
        self.taxonomy_suggestions.get(self.suggestion_cursor)
    }

    /// Moves the autocomplete suggestion cursor up/down.
    pub fn move_cursor(&mut self, delta: isize) {
        let len = self.taxonomy_suggestions.len();
        if len == 0 {
            return;
        }
        let next = (self.suggestion_cursor as isize + delta).clamp(0, len as isize - 1);
        self.suggestion_cursor = next as usize;
    }
}

/// Renders the right collapsible inspector drawer.
pub fn render_inspector(
    app: &AvicullApp,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let width = app.prefs.right_width.clamp(260.0, 310.0);
    let Some(snap) = app.snapshot.as_ref() else {
        return empty_inspector(width, "No archive loaded.", palette).into_any_element();
    };
    let Some(row) = app.grid.active_row(snap) else {
        return empty_inspector(
            width,
            "Select a photo to inspect predictions, override species, or propagate burst edits.",
            palette,
        )
        .into_any_element();
    };

    let preview_key = format!("grid:{}", row.bundle_id);
    let cached_preview = app.grid_cache.get(&preview_key);
    if cached_preview.is_none() && !row.is_evicted {
        app.grid_cache.request(
            preview_key,
            row.clone(),
            snap.archive_root.clone(),
            false,
            app.grid.viewport_generation,
        );
    }
    let preview_el = if let Some(img_data) = cached_preview {
        img(ImageSource::Render(Arc::clone(&img_data.render_image)))
            .w_full()
            .h(px(160.0))
            .rounded_md()
            .object_fit(ObjectFit::Contain)
            .bg(palette.surface_base)
            .into_any_element()
    } else {
        div()
            .w_full()
            .h(px(140.0))
            .rounded_md()
            .bg(palette.surface_base)
            .border_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .text_color(palette.text_muted)
            .child(if row.is_evicted {
                "☁ Cloud-evicted (SF_DATALESS)"
            } else {
                "Loading preview…"
            })
            .into_any_element()
    };

    let filename = row
        .active_primary_path()
        .file_name()
        .and_then(|n| n.to_str())
        .map_or_else(|| row.original_stem.clone(), str::to_string);
    let path_str = row.relative_path.as_ref().map_or_else(
        || row.active_primary_path().display().to_string(),
        |p| p.display().to_string(),
    );

    let owning_child = snap.owning_child_for(&row.bundle_id).cloned();
    let burst_count = row
        .burst_id
        .as_deref()
        .map_or(0, |bid| snap.burst_group(bid).len());
    let has_undo = !app.undo_stack.is_empty();
    let reveal_path = row.active_primary_path().to_path_buf();
    let hydrate_path = row.active_primary_path().to_path_buf();

    let mut candidates_el = div().flex().flex_col().gap_1();
    for (idx, pred) in row.top_predictions.iter().take(3).enumerate() {
        let key_num = idx + 1;
        let common = pred.common_name.clone();
        let score_pct = (pred.combined_score * 100.0).clamp(0.0, 100.0);
        candidates_el = candidates_el.child(
            div()
                .id(SharedString::from(format!("inspector-candidate-{key_num}")))
                .w_full()
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .bg(palette.surface_card)
                .border_1()
                .border_color(palette.border)
                .hover(|s| s.border_color(palette.accent))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.apply_candidate_index(idx, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_1()
                                .rounded_sm()
                                .bg(palette.surface_sidebar)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text_muted)
                                .child(format!("{key_num}")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.text_primary)
                                .truncate()
                                .child(common),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(format!("{score_pct:.0}%")),
                ),
        );
    }

    let mut cat_pills = div().flex().flex_row().flex_wrap().gap_1();
    for cat in INSPECTOR_CATEGORIES {
        let active = app.inspector.species_category == *cat;
        let c = cat.clone();
        cat_pills = cat_pills.child(
            div()
                .id(SharedString::from(format!(
                    "inspector-cat-{}",
                    cat.as_str()
                )))
                .px_2()
                .py_0p5()
                .rounded_sm()
                .cursor_pointer()
                .text_xs()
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
                    this.inspector.species_category = c.clone();
                    cx.notify();
                }))
                .child(match cat {
                    AssetCategory::NoSubjectDetected => "No Subject",
                    other => other.as_str(),
                }),
        );
    }

    let mut suggestions_el = div().flex().flex_col().gap_1();
    for (idx, m) in app.inspector.taxonomy_suggestions.iter().enumerate() {
        let highlighted = idx == app.inspector.suggestion_cursor;
        let name = m.common_name.clone();
        let cat = m.category.clone();
        let is_typo = m.is_typo_suggestion;
        suggestions_el = suggestions_el.child(
            div()
                .id(SharedString::from(format!("inspector-suggestion-{idx}")))
                .px_2()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .bg(if highlighted {
                    palette.surface_selected
                } else {
                    palette.surface_card
                })
                .border_1()
                .border_color(if highlighted {
                    palette.accent
                } else {
                    palette.border
                })
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_1()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.apply_species_correction_to_selection_or_active(&cat, &name, false, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(palette.text_primary)
                        .truncate()
                        .child(m.common_name.clone()),
                )
                .when(is_typo, |el| {
                    el.child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(palette.review)
                            .child("Did you mean?"),
                    )
                }),
        );
    }

    let input_text = if app.inspector.species_query.is_empty() {
        if app.inspector.species_input_focused {
            "|".to_string()
        } else {
            "Type species… (C)".to_string()
        }
    } else if app.inspector.species_input_focused {
        format!("{}|", app.inspector.species_query)
    } else {
        app.inspector.species_query.clone()
    };

    let mut chips = div().flex().flex_row().flex_wrap().gap_1();
    for comp in &row.companion_images {
        let name = comp
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("IMG")
            .to_uppercase();
        chips = chips.child(meta_chip(name, palette));
    }
    for sc in &row.sidecar_files {
        let name = sc
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("META")
            .to_uppercase();
        chips = chips.child(meta_chip(name, palette));
    }

    div()
        .id("right-inspector")
        .w(px(width))
        .flex_shrink_0()
        .h_full()
        .bg(palette.surface_sidebar)
        .border_l_1()
        .border_color(palette.border)
        .p_3()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text_muted)
                .child("INSPECTOR & CURATION"),
        )
        .child(preview_el)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text_primary)
                        .truncate()
                        .child(filename),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .truncate()
                        .child(path_str),
                ),
        )
        .when_some(owning_child, |el, child_rec| {
            let child_root = snap.archive_root.join(&child_rec.child_rel_path);
            let label = child_rec.child_rel_path.clone();
            el.child(
                div()
                    .p_2()
                    .rounded_md()
                    .bg(palette.human_badge_bg)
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
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.human_badge)
                            .truncate()
                            .child(format!("Trip: {label}")),
                    )
                    .child(
                        div()
                            .id("inspector-open-owning-trip")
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
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                this.open_archive(child_root.clone(), cx);
                            }))
                            .child("Open Owning Trip"),
                    ),
            )
        })
        .when(
            !row.companion_images.is_empty() || !row.sidecar_files.is_empty(),
            |el| el.child(chips),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .text_xs()
                .text_color(palette.text_secondary)
                .child(format!(
                    "Date: {}",
                    row.capture_date.as_deref().unwrap_or("Unknown")
                ))
                .child(format!(
                    "Location: {}{}",
                    row.location_name.as_deref().unwrap_or("Unset"),
                    row.location_source
                        .as_deref()
                        .map_or(String::new(), |src| format!(" ({src})"))
                ))
                .when(burst_count > 1, |el| {
                    el.child(meta_chip(format!("Burst: {burst_count} frames"), palette))
                }),
        )
        .when(!row.top_predictions.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.text_muted)
                            .child("AI CANDIDATES (1 / 2 / 3)"),
                    )
                    .child(candidates_el),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text_muted)
                        .child("CORRECT SPECIES (C)"),
                )
                .child(cat_pills)
                .child(
                    div()
                        .id("inspector-species-input")
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(palette.surface_card)
                        .border_1()
                        .border_color(if app.inspector.species_input_focused {
                            palette.border_focus
                        } else {
                            palette.border
                        })
                        .cursor_text()
                        .text_xs()
                        .text_color(if app.inspector.species_query.is_empty() {
                            palette.text_muted
                        } else {
                            palette.text_primary
                        })
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.focus_species_autocomplete(cx);
                        }))
                        .child(input_text),
                )
                .when(!app.inspector.taxonomy_suggestions.is_empty(), |el| {
                    el.child(suggestions_el)
                }),
        )
        .child(
            div()
                .id("inspector-burst-toggle")
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.inspector.toggle_propagate_burst();
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded_sm()
                        .border_1()
                        .border_color(if app.inspector.propagate_burst {
                            palette.accent
                        } else {
                            palette.border_strong
                        })
                        .bg(if app.inspector.propagate_burst {
                            palette.accent
                        } else {
                            palette.surface_card
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::rgb(0xFF_FF_FF))
                        .when(app.inspector.propagate_burst, |el| el.child("✓")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_primary)
                        .child("Propagate to burst (B)"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(inspector_btn(
                    "inspector-validate-btn",
                    "✓ Validate (V)",
                    true,
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.validate_active_bundle(true, cx);
                    }),
                ))
                .child(inspector_btn(
                    "inspector-save-next-btn",
                    "Save & Next",
                    false,
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.commit_inspector_species(true, cx);
                    }),
                ))
                .child(inspector_btn(
                    "inspector-location-btn",
                    "Set Location… (L)",
                    false,
                    palette,
                    cx.listener(|this, _ev, _window, cx| {
                        this.set_active_view(ActiveView::Locations, cx);
                    }),
                ))
                .child(inspector_btn(
                    "inspector-reveal-btn",
                    "Reveal in Finder",
                    false,
                    palette,
                    cx.listener(move |this, _ev, _window, cx| {
                        this.reveal_path(reveal_path.clone(), cx);
                    }),
                ))
                .when(row.is_evicted, |el| {
                    el.child(inspector_btn(
                        "inspector-hydrate-btn",
                        "Hydrate from Cloud",
                        false,
                        palette,
                        cx.listener(move |this, _ev, _window, cx| {
                            this.hydrate_single_file(hydrate_path.clone(), cx);
                        }),
                    ))
                })
                .when(has_undo, |el| {
                    el.child(inspector_btn(
                        "inspector-undo-btn",
                        "Undo Last Edit (⌘Z)",
                        false,
                        palette,
                        cx.listener(|this, _ev, _window, cx| {
                            this.undo_last_edit(cx);
                        }),
                    ))
                }),
        )
        .into_any_element()
}

fn empty_inspector(width: f32, msg: &str, palette: &ThemePalette) -> impl IntoElement {
    div()
        .id("right-inspector")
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
                .child(msg.to_string()),
        )
}

fn meta_chip(label: impl Into<SharedString>, palette: &ThemePalette) -> impl IntoElement {
    div()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(palette.surface_card)
        .border_1()
        .border_color(palette.border)
        .text_xs()
        .text_color(palette.text_secondary)
        .child(label.into())
}

fn inspector_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    primary: bool,
    palette: &ThemePalette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id.into())
        .w_full()
        .px_3()
        .py_1p5()
        .rounded_md()
        .bg(if primary {
            palette.accent
        } else {
            palette.surface_card
        })
        .border_1()
        .border_color(if primary {
            palette.accent
        } else {
            palette.border
        })
        .hover(|s| {
            if primary {
                s.bg(palette.accent_hover)
            } else {
                s.bg(palette.surface_card_hover)
            }
        })
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if primary {
            gpui::rgb(0xFF_FF_FF).into()
        } else {
            palette.text_primary
        })
        .flex()
        .items_center()
        .justify_center()
        .on_click(on_click)
        .child(label.into())
}
