//! High-resolution fullscreen Loupe overlay with instant preview fallback.

use std::sync::Arc;

use gpui::{
    div, img, prelude::*, px, rgb, rgba, Context, FontWeight, ImageSource, MouseButton, ObjectFit,
};

use crate::app::{AvicullApp, LoupeState};
use crate::theme::ThemePalette;

/// Renders the high-resolution Loupe overlay for `loupe`.
pub fn render_loupe(
    app: &AvicullApp,
    loupe: &LoupeState,
    palette: &ThemePalette,
    cx: &mut Context<AvicullApp>,
) -> impl IntoElement {
    let backdrop = if palette.is_dark {
        rgba(0x00_00_00_DC)
    } else {
        rgba(0x14_14_16_DC)
    };
    let fg_primary = rgb(0xF5_F5_F7);
    let fg_muted = rgb(0xB4_B4_BC);

    let row_opt = app
        .snapshot
        .as_ref()
        .and_then(|s| s.rows.get(loupe.row_index));
    let total = app.grid.filtered_indices.len();
    let pos_label = app.grid.active_index.map_or_else(
        || format!("1 / {total}"),
        |i| format!("{} / {total}", i + 1),
    );

    let title = row_opt.map_or_else(
        || loupe.bundle_id.clone(),
        |r| {
            let sp = r.assigned_species.replace('_', " ");
            if sp.is_empty() {
                r.original_stem.clone()
            } else {
                format!("{sp} · {}", r.original_stem)
            }
        },
    );

    // Show high-res image if ready, otherwise show the grid preview instantly and request high-res.
    let img_opt = if let Some(row) = row_opt {
        let hi_key = format!("loupe:{}", row.bundle_id);
        let lo_key = format!("grid:{}", row.bundle_id);
        if let Some(hi) = app.loupe_cache.get(&hi_key) {
            Some(hi)
        } else {
            if let Some(snap) = &app.snapshot {
                if !row.is_evicted {
                    app.loupe_cache.request(
                        hi_key,
                        row.clone(),
                        snap.archive_root.clone(),
                        true,
                        app.grid.viewport_generation,
                    );
                }
            }
            app.grid_cache.get(&lo_key)
        }
    } else {
        None
    };

    let stage = if let Some(cached) = img_opt {
        img(ImageSource::Render(Arc::clone(&cached.render_image)))
            .max_w_full()
            .max_h_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    } else {
        div()
            .text_sm()
            .text_color(fg_muted)
            .child(if row_opt.is_some_and(|r| r.is_evicted) {
                "☁ Cloud-evicted — hydrate in Inspector to view high-res."
            } else {
                "Loading high-resolution preview…"
            })
            .into_any_element()
    };

    let footer_text = row_opt.map_or_else(String::new, |r| {
        format!(
            "{}  ·  {}  ·  {:.0}%",
            r.capture_date.as_deref().unwrap_or("Unknown date"),
            r.location_name.as_deref().unwrap_or("Unset location"),
            (r.confidence * 100.0).clamp(0.0, 100.0),
        )
    });

    div()
        .id("loupe-overlay")
        .absolute()
        .inset_0()
        .bg(backdrop)
        .flex()
        .flex_col()
        .justify_between()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _ev, _window, cx| {
                this.loupe = None;
                cx.notify();
            }),
        )
        .child(
            div()
                .h(px(48.0))
                .px_4()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg_primary)
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(div().text_xs().text_color(fg_muted).child(pos_label))
                        .child(
                            div()
                                .id("loupe-close-btn")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(rgba(0xFF_FF_FF_22))
                                .hover(|s| s.bg(rgba(0xFF_FF_FF_38)))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg_primary)
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.loupe = None;
                                    cx.notify();
                                }))
                                .child("Close (Esc)"),
                        ),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .px_4()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .id("loupe-prev-btn")
                        .px_3()
                        .py_4()
                        .rounded_md()
                        .bg(rgba(0xFF_FF_FF_14))
                        .hover(|s| s.bg(rgba(0xFF_FF_FF_28)))
                        .cursor_pointer()
                        .text_lg()
                        .text_color(fg_primary)
                        .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.step_loupe(-1, cx);
                        }))
                        .child("←"),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                            cx.stop_propagation();
                        })
                        .child(stage),
                )
                .child(
                    div()
                        .id("loupe-next-btn")
                        .px_3()
                        .py_4()
                        .rounded_md()
                        .bg(rgba(0xFF_FF_FF_14))
                        .hover(|s| s.bg(rgba(0xFF_FF_FF_28)))
                        .cursor_pointer()
                        .text_lg()
                        .text_color(fg_primary)
                        .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.step_loupe(1, cx);
                        }))
                        .child("→"),
                ),
        )
        .child(
            div()
                .h(px(44.0))
                .px_4()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
                    cx.stop_propagation();
                })
                .child(div().text_xs().text_color(fg_muted).child(footer_text))
                .child(
                    div()
                        .text_xs()
                        .text_color(fg_muted)
                        .child("←/→ Navigate · V Validate · B Burst · C Species · Esc Close"),
                )
                .child(
                    div()
                        .id("loupe-validate-btn")
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(palette.accent)
                        .hover(|s| s.bg(palette.accent_hover))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(0xFF_FF_FF))
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.validate_active_bundle(true, cx);
                        }))
                        .child("✓ Validate (V)"),
                ),
        )
}
