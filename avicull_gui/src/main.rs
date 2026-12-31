use avicull_gui::prefs::GuiPrefs;
use avicull_gui::theme::ThemePalette;
use gpui::{
    div, prelude::*, px, size, App, Bounds, Context, TitlebarOptions, Window, WindowAppearance,
    WindowBounds, WindowOptions,
};
use gpui_platform::application;

struct AvicullWindow;

impl Render for AvicullWindow {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let is_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let palette = ThemePalette::for_appearance(is_dark);
        div().size_full().bg(palette.surface_base)
    }
}

fn main() {
    let prefs = GuiPrefs::load();
    let (width, height) = prefs.window_size.unwrap_or((1200.0, 800.0));
    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("avicull".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| AvicullWindow),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
