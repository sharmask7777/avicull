//! Collapsible left workspace sidebar (`200–240 px`).
//!
//! Renders Archives, Views with live counts, grouped Actions derived strictly from
//! `avicull::cli_descriptors::all_command_descriptors()`, and the subtle deferred
//! `Mount (issue #115)` note.

use std::path::PathBuf;

use avicull::cli_descriptors::{CommandDescriptor, CommandId, SafetyBadge};
use gpui::{div, prelude::*, px, Context, FontWeight, SharedString};

use crate::app::{ActiveView, AvicullApp};
use crate::theme::ThemePalette;

/// Sidebar section bucket matching the Hybrid A + C workspace layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarActionSection {
    Core,
    CatalogAndSafety,
    UtilitiesAndHelp,
}

impl SidebarActionSection {
    /// Display header for the sidebar action group.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Core => "Core",
            Self::CatalogAndSafety => "Catalog & Safety",
            Self::UtilitiesAndHelp => "Utilities & Help",
        }
    }
}

/// Assigns each active [`CommandId`] to its sidebar action group without dropping any descriptor.
#[must_use]
pub const fn sidebar_section_for(id: CommandId) -> SidebarActionSection {
    match id {
        CommandId::Organize | CommandId::OrganizeAll | CommandId::Reclassify | CommandId::Scan => {
            SidebarActionSection::Core
        }
        CommandId::Location
        | CommandId::RenderCatalog
        | CommandId::Relink
        | CommandId::Clean
        | CommandId::Correct => SidebarActionSection::CatalogAndSafety,
        CommandId::Report
        | CommandId::CompactPreviews
        | CommandId::Models
        | CommandId::Update
        | CommandId::CreateMockDataset
        | CommandId::Help => SidebarActionSection::UtilitiesAndHelp,
    }
}

fn archive_display_name(path: &std::path::Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map_or_else(|| path.display().to_string(), str::to_string)
}

fn safety_tag(safety: SafetyBadge) -> &'static str {
    match safety {
        SafetyBadge::ReadOnly => "Read-Only",
        SafetyBadge::CatalogOnly => "Catalog",
        SafetyBadge::Reversible => "Undoable",
    }
}

/// Renders the collapsible left sidebar (`200–240 px`).
pub fn render_sidebar(
    app: &AvicullApp,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let counts = app.view_counts();
    let width = app.sidebar_width.clamp(200.0, 240.0);

    let mut archives_section = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(section_heading("ARCHIVES", palette));

    if app.prefs.recent_archives.is_empty() {
        archives_section = archives_section.child(
            div()
                .px_2()
                .py_1()
                .text_xs()
                .text_color(palette.text_muted)
                .child("No recent archives"),
        );
    } else {
        for (idx, path) in app.prefs.recent_archives.iter().enumerate().take(6) {
            let is_active = app.active_archive.as_deref() == Some(path.as_path());
            let open_path: PathBuf = path.clone();
            archives_section = archives_section.child(
                div()
                    .id(SharedString::from(format!("sidebar-archive-{idx}")))
                    .flex()
                    .flex_col()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .bg(if is_active {
                        palette.surface_selected
                    } else {
                        palette.surface_sidebar
                    })
                    .hover(|s| s.bg(palette.surface_card_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.open_archive(open_path.clone(), cx);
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
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if is_active {
                                        palette.accent
                                    } else {
                                        palette.text_primary
                                    })
                                    .truncate()
                                    .child(archive_display_name(path)),
                            )
                            .when(is_active && app.snapshot.is_some(), |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child(format!("{}", counts.total)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .truncate()
                            .child(path.display().to_string()),
                    ),
            );
        }
    }

    archives_section = archives_section.child(
        div()
            .id("sidebar-open-folder")
            .mt_1()
            .px_2()
            .py_1p5()
            .rounded_md()
            .bg(palette.surface_card)
            .border_1()
            .border_color(palette.border)
            .hover(|s| s.border_color(palette.accent))
            .cursor_pointer()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.accent)
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.prompt_open_folder(cx);
            }))
            .child("+ Open Folder…"),
    );

    let views_section = div()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(section_heading("VIEWS", palette))
        .child(view_row(
            ActiveView::CatalogGrid,
            Some(counts.total),
            app.active_view == ActiveView::CatalogGrid,
            palette,
            cx,
        ))
        .child(view_row(
            ActiveView::NeedsReview,
            Some(counts.needs_review),
            app.active_view == ActiveView::NeedsReview,
            palette,
            cx,
        ))
        .child(view_row(
            ActiveView::SpeciesTally,
            Some(counts.species),
            app.active_view == ActiveView::SpeciesTally,
            palette,
            cx,
        ))
        .child(view_row(
            ActiveView::ReviewDiff,
            None,
            app.active_view == ActiveView::ReviewDiff,
            palette,
            cx,
        ))
        .child(view_row(
            ActiveView::EvictedFiles,
            Some(counts.evicted),
            app.active_view == ActiveView::EvictedFiles,
            palette,
            cx,
        ))
        .child(view_row(
            ActiveView::Locations,
            None,
            app.active_view == ActiveView::Locations,
            palette,
            cx,
        ))
        .child(view_row(
            ActiveView::HelpGuide,
            None,
            app.active_view == ActiveView::HelpGuide,
            palette,
            cx,
        ));

    let mut actions_section = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(section_heading("ACTIONS", palette));

    for section in [
        SidebarActionSection::Core,
        SidebarActionSection::CatalogAndSafety,
        SidebarActionSection::UtilitiesAndHelp,
    ] {
        let group_cmds: Vec<&CommandDescriptor> = app
            .commands
            .iter()
            .filter(|desc| sidebar_section_for(desc.id) == section)
            .collect();
        if group_cmds.is_empty() {
            continue;
        }
        let mut group_el = div().flex().flex_col().gap_0p5().child(
            div()
                .px_2()
                .pb_0p5()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text_muted)
                .child(section.label()),
        );
        for desc in group_cmds {
            let cmd_id = desc.id;
            let tag_color = match desc.safety {
                SafetyBadge::ReadOnly => palette.confirmed,
                SafetyBadge::CatalogOnly => palette.accent,
                SafetyBadge::Reversible => palette.review,
            };
            group_el = group_el.child(
                div()
                    .id(SharedString::from(format!("sidebar-cmd-{}", desc.cli_name)))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(if app.active_action_sheet == Some(cmd_id) {
                        palette.surface_selected
                    } else {
                        palette.surface_sidebar
                    })
                    .hover(|s| s.bg(palette.surface_card_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.open_action_sheet(cmd_id, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(palette.text_primary)
                            .truncate()
                            .child(desc.title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(tag_color)
                            .child(safety_tag(desc.safety)),
                    ),
            );
        }
        actions_section = actions_section.child(group_el);
    }

    let storage_note = div()
        .flex()
        .flex_col()
        .gap_0p5()
        .pt_2()
        .border_t_1()
        .border_color(palette.border)
        .child(section_heading("STORAGE", palette))
        .child(
            div()
                .px_2()
                .py_1()
                .text_xs()
                .text_color(palette.text_muted)
                .child("Mount (issue #115) — deferred"),
        );

    div()
        .id("left-sidebar")
        .w(px(width))
        .flex_shrink_0()
        .h_full()
        .bg(palette.surface_sidebar)
        .border_r_1()
        .border_color(palette.border)
        .flex()
        .flex_col()
        .min_h_0()
        .child(
            div()
                .id("sidebar-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .p_2p5()
                        .child(archives_section)
                        .child(views_section)
                        .child(actions_section)
                        .child(storage_note),
                ),
        )
}

fn section_heading(label: &'static str, palette: &ThemePalette) -> impl IntoElement {
    div()
        .px_2()
        .pb_0p5()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.text_muted)
        .child(label)
}

fn view_row(
    view: ActiveView,
    count: Option<usize>,
    is_active: bool,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let badge_fg = if is_active {
        palette.accent
    } else if matches!(view, ActiveView::NeedsReview) && count.is_some_and(|c| c > 0) {
        palette.review
    } else if matches!(view, ActiveView::EvictedFiles) && count.is_some_and(|c| c > 0) {
        palette.error
    } else {
        palette.text_muted
    };

    div()
        .id(SharedString::from(format!("sidebar-view-{}", view.slug())))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_1()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(if is_active {
            palette.surface_selected
        } else {
            palette.surface_sidebar
        })
        .hover(|s| s.bg(palette.surface_card_hover))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            this.set_active_view(view, cx);
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if is_active {
                    palette.accent
                } else {
                    palette.text_primary
                })
                .truncate()
                .child(view.label()),
        )
        .when_some(count, |el, n| {
            el.child(
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(palette.surface_card)
                    .text_xs()
                    .text_color(badge_fg)
                    .child(format!("{n}")),
            )
        })
}
