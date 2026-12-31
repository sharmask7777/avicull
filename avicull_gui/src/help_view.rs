//! Help Guide view rendering all 9 built-in `avicull::help::HelpTopic` manuals.

use avicull::cli_descriptors::CommandId;
use avicull::help::{list_topics, HelpTopic};
use gpui::{div, prelude::*, px, Context, FontWeight, SharedString};

use crate::app::AvicullApp;
use crate::theme::ThemePalette;

/// Resolves a topic slug from [`list_topics`] into its [`HelpTopic`] enum variant.
#[must_use]
pub fn topic_from_slug(slug: &str) -> Option<HelpTopic> {
    slug.parse::<HelpTopic>().ok()
}

/// Returns related CLI action shortcuts displayed at the top of a help topic manual.
#[must_use]
pub fn related_commands(topic: HelpTopic) -> Vec<CommandId> {
    match topic {
        HelpTopic::Quickstart => vec![
            CommandId::Scan,
            CommandId::Organize,
            CommandId::RenderCatalog,
            CommandId::Report,
        ],
        HelpTopic::Organize => vec![
            CommandId::Organize,
            CommandId::OrganizeAll,
            CommandId::Reclassify,
        ],
        HelpTopic::Scan => vec![CommandId::Scan, CommandId::Location],
        HelpTopic::Invariants => vec![CommandId::Scan, CommandId::Relink, CommandId::Clean],
        HelpTopic::Models => vec![CommandId::Models],
        HelpTopic::Update => vec![CommandId::Update],
        HelpTopic::Mount => vec![],
        HelpTopic::Catalog => vec![CommandId::RenderCatalog, CommandId::CompactPreviews],
        HelpTopic::All => vec![
            CommandId::Organize,
            CommandId::Scan,
            CommandId::RenderCatalog,
            CommandId::Report,
        ],
    }
}

/// UI state for the searchable Help Guide view.
#[derive(Debug, Clone)]
pub struct HelpViewState {
    /// Currently selected documentation topic.
    pub selected_topic: HelpTopic,
    /// Active topic search query.
    pub query: String,
    /// Whether keystrokes should currently feed the Help search bar.
    pub search_focused: bool,
}

impl Default for HelpViewState {
    fn default() -> Self {
        Self {
            selected_topic: HelpTopic::Quickstart,
            query: String::new(),
            search_focused: false,
        }
    }
}

impl HelpViewState {
    /// Returns all matching `(HelpTopic, slug, summary)` entries from [`list_topics`].
    #[must_use]
    pub fn filtered_topics(&self) -> Vec<(HelpTopic, &'static str, &'static str)> {
        let q = self.query.trim().to_lowercase();
        list_topics()
            .into_iter()
            .filter_map(|(slug, summary)| {
                let topic = topic_from_slug(slug)?;
                if q.is_empty() {
                    return Some((topic, slug, summary));
                }
                let matches = slug.to_lowercase().contains(&q)
                    || summary.to_lowercase().contains(&q)
                    || topic.title().to_lowercase().contains(&q)
                    || topic.content().to_lowercase().contains(&q);
                matches.then_some((topic, slug, summary))
            })
            .collect()
    }
}

/// Renders the two-pane Help Guide covering all 9 `avicull::help::HelpTopic` manuals.
pub fn render_help_view(
    app: &AvicullApp,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let topics = app.help_state.filtered_topics();
    let selected = app.help_state.selected_topic;
    let related = related_commands(selected);
    let search_text = if app.help_state.query.is_empty() {
        if app.help_state.search_focused {
            "|".to_string()
        } else {
            "Search manuals…".to_string()
        }
    } else if app.help_state.search_focused {
        format!("{}|", app.help_state.query)
    } else {
        app.help_state.query.clone()
    };
    let search_color = if app.help_state.query.is_empty() {
        palette.text_muted
    } else {
        palette.text_primary
    };
    let search_border = if app.help_state.search_focused {
        palette.border_focus
    } else {
        palette.border
    };

    let mut topic_list = div().flex().flex_col().gap_1().p_2();
    if topics.is_empty() {
        topic_list = topic_list.child(
            div()
                .px_2()
                .py_3()
                .text_xs()
                .text_color(palette.text_muted)
                .child("No topics match your search."),
        );
    } else {
        for (idx, (topic, slug, summary)) in topics.into_iter().enumerate() {
            let is_active = topic == selected;
            let row_bg = if is_active {
                palette.surface_selected
            } else {
                palette.surface_sidebar
            };
            let title_color = if is_active {
                palette.accent
            } else {
                palette.text_primary
            };
            topic_list = topic_list.child(
                div()
                    .id(SharedString::from(format!("help-topic-{idx}")))
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .px_2p5()
                    .py_2()
                    .rounded_md()
                    .bg(row_bg)
                    .hover(|s| s.bg(palette.surface_card_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.open_help_topic(topic, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(title_color)
                                    .truncate()
                                    .child(topic.title()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(slug),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.text_secondary)
                            .truncate()
                            .child(summary),
                    ),
            );
        }
    }

    let mut action_strip = div().flex().flex_row().flex_wrap().items_center().gap_2();
    if selected == HelpTopic::Mount {
        action_strip = action_strip.child(
            div()
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(palette.review_bg)
                .text_xs()
                .text_color(palette.review)
                .child("Deferred in v1 — tracked under issue #115"),
        );
    } else {
        for cmd_id in related {
            let label = app
                .commands
                .iter()
                .find(|d| d.id == cmd_id)
                .map_or(cmd_id.cli_name(), |d| d.title);
            action_strip = action_strip.child(
                div()
                    .id(SharedString::from(format!(
                        "help-jump-{}",
                        cmd_id.cli_name()
                    )))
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
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.open_action_sheet(cmd_id, cx);
                    }))
                    .child(format!("Open {label}…")),
            );
        }
    }

    div()
        .flex()
        .flex_row()
        .size_full()
        .min_w_0()
        .min_h_0()
        .child(
            div()
                .w(px(230.0))
                .flex_shrink_0()
                .h_full()
                .flex()
                .flex_col()
                .bg(palette.surface_sidebar)
                .border_r_1()
                .border_color(palette.border)
                .child(
                    div()
                        .p_2p5()
                        .border_b_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .id("help-search-box")
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(palette.surface_card)
                                .border_1()
                                .border_color(search_border)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.help_state.search_focused = true;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(search_color)
                                        .truncate()
                                        .child(search_text),
                                )
                                .when(!app.help_state.query.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .id("help-search-clear")
                                            .px_1()
                                            .text_xs()
                                            .text_color(palette.text_muted)
                                            .hover(|s| s.text_color(palette.text_primary))
                                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                                this.help_state.query.clear();
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .id("help-topics-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(topic_list),
                ),
        )
        .child(
            div()
                .id("help-content-scroll")
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .overflow_y_scroll()
                .bg(palette.surface_base)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .p_6()
                        .max_w(px(860.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .pb_3()
                                .border_b_1()
                                .border_color(palette.border)
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(palette.text_muted)
                                        .child(format!("AVICULL HELP · {}", selected)),
                                )
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(palette.text_primary)
                                        .child(selected.title()),
                                )
                                .child(action_strip),
                        )
                        .child(
                            div()
                                .p_4()
                                .rounded_lg()
                                .bg(palette.surface_card)
                                .border_1()
                                .border_color(palette.border)
                                .text_sm()
                                .text_color(palette.text_primary)
                                .child(selected.content()),
                        ),
                ),
        )
}
