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
        let app_slot: std::rc::Rc<std::cell::RefCell<Option<gpui::Entity<AvicullApp>>>> =
            std::rc::Rc::new(std::cell::RefCell::new(None));
        let app_slot_quit = std::rc::Rc::clone(&app_slot);

        cx.on_app_quit(move |cx: &mut App| {
            let entity = app_slot_quit.borrow().clone();
            let shutdown =
                entity.map(|entity| entity.update(cx, |app, cx| app.prepare_for_quit(cx)));
            async move {
                if let Some(task) = shutdown {
                    task.await;
                }
            }
        })
        .detach();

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
                *app_slot.borrow_mut() = Some(entity.clone());
                let focus = entity.read(cx).focus_handle.clone();
                window.focus(&focus, cx);
                entity
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
