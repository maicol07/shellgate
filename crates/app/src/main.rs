#![windows_subsystem = "windows"]

mod cleanup;
mod details;
mod form;
mod hub;
mod live;
mod log;
mod settings;
mod text;

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_winui::WinUiRoot;
use shellgate_core::Settings;

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_winui::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.0), px(800.0)), cx))),
            window_min_size: Some(size(px(720.0), px(480.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("Shellgate".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        // A malformed file is reported by the window itself.
        let backdrop = settings::backdrop(Settings::load().is_ok_and(|s| s.mica_alt));
        WinUiRoot::open_window(options, backdrop, cx, |_, cx| cx.new(hub::Hub::new)).detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}
