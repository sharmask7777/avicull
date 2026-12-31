use avicull_gui::app::{sanitize_window_size, AvicullApp};
use avicull_gui::prefs::GuiPrefs;
use gpui::{
    px, size, App, AppContext, Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions,
};
use gpui_platform::application;

fn main() {
    let prefs = GuiPrefs::load();
    let (width, height) = sanitize_window_size(prefs.window_size);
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
            move |window, cx| {
                let entity = cx.new(|cx| AvicullApp::with_prefs(prefs.clone(), true, cx));
                let focus = entity.read(cx).focus_handle.clone();
                window.focus(&focus, cx);
                entity
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
