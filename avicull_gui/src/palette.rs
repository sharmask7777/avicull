//! Fuzzy `⌘K` Command Palette spanning views, CLI actions, and help topics.

use avicull::cli_descriptors::{CommandDescriptor, CommandId, SafetyBadge};
use avicull::help::{list_topics, HelpTopic};
use gpui::{
    div, prelude::*, px, rgba, Context, FontWeight, KeyDownEvent, MouseButton, ScrollHandle,
    SharedString,
};

use crate::app::{ActiveView, AvicullApp};
use crate::help_view::topic_from_slug;
use crate::theme::ThemePalette;

/// Target action triggered when executing a command palette entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteItemKind {
    /// Switch to a workspace view.
    View(ActiveView),
    /// Open an action sheet for an active `avicull` CLI subcommand.
    Action(CommandId),
    /// Open a built-in `HelpTopic` manual in the Help Guide view.
    Help(HelpTopic),
}

/// Single searchable entry in the `⌘K` command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteItem {
    /// Item dispatch target.
    pub kind: PaletteItemKind,
    /// Primary display title.
    pub title: String,
    /// Secondary descriptive subtitle.
    pub subtitle: String,
    /// Short badge label shown on the right edge.
    pub badge: &'static str,
    /// Pre-lowercased searchable text blob including CLI aliases and help body.
    search_title: String,
    search_subtitle: String,
    search_body: String,
}

impl PaletteItem {
    /// Builds a palette entry for a workspace view.
    #[must_use]
    pub fn view(view: ActiveView) -> Self {
        let title = view.label().to_string();
        let subtitle = view.description().to_string();
        Self {
            kind: PaletteItemKind::View(view),
            search_title: title.to_lowercase(),
            search_subtitle: subtitle.to_lowercase(),
            search_body: format!("view navigate {}", title.to_lowercase()),
            title,
            subtitle,
            badge: "View",
        }
    }

    /// Builds a palette entry from a `clap`-derived [`CommandDescriptor`].
    #[must_use]
    pub fn action(desc: &CommandDescriptor) -> Self {
        let badge = match desc.safety {
            SafetyBadge::ReadOnly => "Read-Only",
            SafetyBadge::CatalogOnly => "Catalog",
            SafetyBadge::Reversible => "Reversible",
        };
        let title = desc.title.to_string();
        let subtitle = format!("avicull {} — {}", desc.cli_name, desc.description);
        let search_body =
            format!("{} {} {}", desc.cli_name, title, desc.description).to_lowercase();
        Self {
            kind: PaletteItemKind::Action(desc.id),
            search_title: format!("{} {}", title.to_lowercase(), desc.cli_name),
            search_subtitle: desc.description.to_lowercase(),
            search_body,
            title,
            subtitle,
            badge,
        }
    }

    /// Builds a palette entry for a built-in [`HelpTopic`] manual.
    #[must_use]
    pub fn help(slug: &'static str, summary: &'static str, topic: HelpTopic) -> Self {
        let title = format!("Help: {}", topic.title());
        let subtitle = format!("{slug} — {summary}");
        let search_body = format!("{slug} {summary} {}", topic.content()).to_lowercase();
        Self {
            kind: PaletteItemKind::Help(topic),
            search_title: format!("{} {}", slug, topic.title().to_lowercase()),
            search_subtitle: summary.to_lowercase(),
            search_body,
            title,
            subtitle,
            badge: "Help",
        }
    }
}

/// Interactive state for the `⌘K` fuzzy Command Palette.
#[derive(Debug, Clone)]
pub struct CommandPalette {
    /// Whether the palette modal is currently visible.
    pub is_open: bool,
    /// Current search query typed by the user.
    pub query: String,
    /// Highlighted row index inside the filtered result list.
    pub selected_index: usize,
    /// Scroll handle keeping the keyboard-selected row visible inside the results list.
    pub scroll_handle: ScrollHandle,
    items: Vec<PaletteItem>,
}

impl CommandPalette {
    /// Builds a palette populated from all workspace views, active CLI descriptors, and help topics.
    #[must_use]
    pub fn new(commands: &[CommandDescriptor]) -> Self {
        let mut items = Vec::new();
        for &view in ActiveView::ALL {
            items.push(PaletteItem::view(view));
        }
        for desc in commands {
            items.push(PaletteItem::action(desc));
        }
        for (slug, summary) in list_topics() {
            if let Some(topic) = topic_from_slug(slug) {
                items.push(PaletteItem::help(slug, summary, topic));
            }
        }
        Self {
            is_open: false,
            query: String::new(),
            selected_index: 0,
            scroll_handle: ScrollHandle::new(),
            items,
        }
    }

    /// Opens the palette and resets query/selection.
    pub fn open(&mut self) {
        self.is_open = true;
        self.query.clear();
        self.selected_index = 0;
        self.scroll_handle.scroll_to_item(0);
    }

    /// Closes the palette and clears the active query.
    pub fn close(&mut self) {
        self.is_open = false;
        self.query.clear();
        self.selected_index = 0;
        self.scroll_handle.scroll_to_item(0);
    }

    /// Replaces the search query and clamps selection back to the first match.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.selected_index = 0;
        self.scroll_handle.scroll_to_item(0);
    }

    /// Moves keyboard selection up/down within the currently filtered results.
    pub fn move_selection(&mut self, delta: isize) {
        let count = self.filtered_items().len();
        if count == 0 {
            self.selected_index = 0;
            return;
        }
        let max_idx = count.saturating_sub(1);
        if delta < 0 {
            let step = delta.unsigned_abs();
            self.selected_index = self.selected_index.saturating_sub(step);
        } else {
            let step = usize::try_from(delta).unwrap_or(0);
            self.selected_index = self.selected_index.saturating_add(step).min(max_idx);
        }
        self.scroll_handle.scroll_to_item(self.selected_index);
    }

    /// Returns the currently highlighted palette item, if any match exists.
    #[must_use]
    pub fn selected_item(&self) -> Option<&PaletteItem> {
        let matches = self.filtered_items();
        matches
            .get(self.selected_index.min(matches.len().saturating_sub(1)))
            .map(|(_, item)| *item)
    }

    /// Returns `(score, item)` pairs matching `self.query`, sorted descending by score.
    #[must_use]
    pub fn filtered_items(&self) -> Vec<(i32, &PaletteItem)> {
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            return self.items.iter().map(|item| (0, item)).collect();
        }

        let mut scored: Vec<(i32, usize, &PaletteItem)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                let score = score_palette_item(&q, item)?;
                Some((score, idx, item))
            })
            .collect();

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored
            .into_iter()
            .map(|(score, _, item)| (score, item))
            .collect()
    }

    /// Handles a key event while the palette is open.
    ///
    /// Returns `Some(item)` when Enter selects an item, or `None` otherwise.
    pub fn handle_key(&mut self, event: &KeyDownEvent) -> Option<PaletteItem> {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        match key {
            "up" => {
                self.move_selection(-1);
                None
            }
            "down" => {
                self.move_selection(1);
                None
            }
            "enter" => self.selected_item().cloned(),
            "backspace" => {
                self.query.pop();
                self.selected_index = 0;
                self.scroll_handle.scroll_to_item(0);
                None
            }
            _ => {
                if mods.platform || mods.control || mods.alt {
                    return None;
                }
                if let Some(ch) = &event.keystroke.key_char {
                    let filtered: String = ch.chars().filter(|c| !c.is_control()).collect();
                    if !filtered.is_empty() {
                        self.query.push_str(&filtered);
                        self.selected_index = 0;
                        self.scroll_handle.scroll_to_item(0);
                    }
                } else if key.len() == 1 {
                    let ch = key.chars().next()?;
                    if !ch.is_control() {
                        self.query.push(ch);
                        self.selected_index = 0;
                        self.scroll_handle.scroll_to_item(0);
                    }
                } else if key == "space" {
                    self.query.push(' ');
                    self.selected_index = 0;
                    self.scroll_handle.scroll_to_item(0);
                }
                None
            }
        }
    }
}

fn score_palette_item(query_lower: &str, item: &PaletteItem) -> Option<i32> {
    if let Some(s) = fuzzy_score(query_lower, &item.search_title) {
        return Some(s + 300);
    }
    if let Some(s) = fuzzy_score(query_lower, &item.search_subtitle) {
        return Some(s + 150);
    }
    // Body text uses substring-only matching to avoid scattered subsequence false positives.
    if item.search_body.contains(query_lower) {
        return Some(60);
    }
    None
}

/// Computes a lightweight fuzzy match score for `query_lower` against `candidate_lower`.
#[must_use]
pub fn fuzzy_score(query_lower: &str, candidate_lower: &str) -> Option<i32> {
    if query_lower.is_empty() {
        return Some(0);
    }
    if candidate_lower.starts_with(query_lower) {
        return Some(200);
    }
    if let Some(pos) = candidate_lower.find(query_lower) {
        let bonus = if pos == 0
            || candidate_lower
                .as_bytes()
                .get(pos.saturating_sub(1))
                .is_some_and(|b| matches!(b, b' ' | b'-' | b'_' | b':' | b'/'))
        {
            40
        } else {
            0
        };
        let penalty = i32::try_from(pos.min(80)).unwrap_or(80);
        return Some(140 + bonus - penalty);
    }

    let mut q_chars = query_lower.chars();
    let mut target = q_chars.next()?;
    let mut score = 0_i32;
    let mut streak = 0_i32;
    let mut prev_sep = true;

    for ch in candidate_lower.chars() {
        if ch == target {
            streak += 1;
            score += 10 + streak * 4 + if prev_sep { 12 } else { 0 };
            if let Some(next) = q_chars.next() {
                target = next;
            } else {
                return Some(score);
            }
        } else {
            streak = 0;
        }
        prev_sep = matches!(ch, ' ' | '-' | '_' | ':' | '/');
    }

    None
}

/// Renders the centered `⌘K` Command Palette overlay when open.
pub fn render_palette_overlay(
    app: &AvicullApp,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let matches = app.palette.filtered_items();
    let selected = app
        .palette
        .selected_index
        .min(matches.len().saturating_sub(1));
    let query_display = if app.palette.query.is_empty() {
        "Search views, CLI actions, and help topics…".to_string()
    } else {
        format!("{}|", app.palette.query)
    };
    let query_color = if app.palette.query.is_empty() {
        palette.text_muted
    } else {
        palette.text_primary
    };

    let backdrop_color = if palette.is_dark {
        rgba(0x00_00_00_99)
    } else {
        rgba(0x00_00_00_55)
    };

    // Attach rows as direct children of the scroll container so ScrollHandle::scroll_to_item
    // indexes the highlighted row directly.
    let mut rows = div()
        .id("palette-results-scroll")
        .track_scroll(&app.palette.scroll_handle)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_0p5()
        .p_2();
    if matches.is_empty() {
        rows = rows.child(
            div()
                .px_3()
                .py_4()
                .text_sm()
                .text_color(palette.text_muted)
                .child("No matching views, actions, or help topics."),
        );
    } else {
        for (idx, (_, item)) in matches.iter().enumerate().take(40) {
            let is_selected = idx == selected;
            let row_bg = if is_selected {
                palette.surface_selected
            } else {
                palette.surface_elevated
            };
            let badge_fg = match item.kind {
                PaletteItemKind::View(_) => palette.accent,
                PaletteItemKind::Help(_) => palette.human_badge,
                PaletteItemKind::Action(_) => match item.badge {
                    "Read-Only" => palette.confirmed,
                    "Catalog" => palette.accent,
                    _ => palette.review,
                },
            };
            let badge_bg = match item.kind {
                PaletteItemKind::View(_) => palette.accent_subtle,
                PaletteItemKind::Help(_) => palette.human_badge_bg,
                PaletteItemKind::Action(_) => match item.badge {
                    "Read-Only" => palette.confirmed_bg,
                    "Catalog" => palette.accent_subtle,
                    _ => palette.review_bg,
                },
            };

            let item_clone = (*item).clone();
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("palette-item-{idx}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(row_bg)
                    .hover(|s| s.bg(palette.surface_card_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.execute_palette_item(&item_clone, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(palette.text_primary)
                                    .truncate()
                                    .child(item.title.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.text_secondary)
                                    .truncate()
                                    .child(item.subtitle.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(badge_bg)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(badge_fg)
                            .child(item.badge),
                    ),
            );
        }
        if matches.len() > 40 {
            rows = rows.child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child(format!(
                        "Showing first 40 of {} matches — refine your search",
                        matches.len()
                    )),
            );
        }
    }

    div()
        .id("palette-backdrop")
        .absolute()
        .inset_0()
        .bg(backdrop_color)
        .flex()
        .flex_col()
        .items_center()
        .pt(px(72.0))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _ev, _window, cx| {
                this.close_palette(cx);
            }),
        )
        .child(
            div()
                .id("palette-card")
                .w(px(560.0))
                .max_h(px(460.0))
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded_lg()
                .bg(palette.surface_elevated)
                .border_1()
                .border_color(palette.border_strong)
                .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .border_b_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.accent)
                                .child("⌘K"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(query_color)
                                .truncate()
                                .child(query_display),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(format!("{} matches", matches.len())),
                        ),
                )
                .child(rows)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(palette.border)
                        .bg(palette.surface_sidebar)
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("↑↓ Navigate · ↵ Open · Esc Close")
                        .child("Type to filter views, CLI actions & manuals"),
                ),
        )
}
