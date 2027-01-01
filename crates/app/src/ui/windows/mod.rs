//! On Windows the components are those of WinUI.

mod buttons;
mod fields;
mod files;
mod layout;
mod page;
mod shell;
mod status;

pub use fields::surface;
use gpui::{App, Entity, Render, SharedString, Window, WindowOptions};
pub use gpui_platform::application;
pub use gpui_winui::*;
pub use layout::{ScrollViewHandle, scroll_handle};
pub use page::{
    HAS_MICA, LIST, MONO, SETTINGS_WINDOW, SMALL, TEXT, TITLE, answers, fact, hairline, in_order, setting_row,
    title_bar, titlebar,
};

/// Sets what is not empty.
fn with<T>(component: T, text: SharedString, set: impl Fn(T, SharedString) -> T) -> T {
    if text.is_empty() { component } else { set(component, text) }
}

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

/// The settings are a page here.
pub fn window_panes(
    _: &[(SharedString, icons::Glyph)],
    _: usize,
    _: impl Fn(usize, &mut App) + 'static,
    _: &mut Window,
    _: &mut App,
) {
}

pub fn set_mica_alt(mica_alt: bool, window: &mut Window, cx: &mut App) {
    WinUiRoot::set_backdrop(backdrop(mica_alt), window, cx);
}
