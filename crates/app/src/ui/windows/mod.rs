//! On Windows the components are those of WinUI.

mod shell;

use gpui::{App, Entity, Render, Window, WindowOptions};
pub use gpui_platform::application;
pub use gpui_winui::*;

fn backdrop(mica_alt: bool) -> SystemBackdrop {
    if mica_alt { SystemBackdrop::MicaAlt } else { SystemBackdrop::Mica }
}

pub fn open_window<V: Render>(
    options: WindowOptions,
    mica_alt: bool,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) {
    WinUiRoot::open_window(options, backdrop(mica_alt), cx, build).detach();
}

pub fn set_mica_alt(mica_alt: bool, window: &mut Window, cx: &mut App) {
    WinUiRoot::set_backdrop(backdrop(mica_alt), window, cx);
}
