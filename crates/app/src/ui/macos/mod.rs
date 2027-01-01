//! On macOS the components are those of `gpui-component`, or of AppKit, with the theme of the system. Of WinUI there
//! are only the names of the icons, the colours, the answers of the dialogs and the root of the windows.

mod appkit;
mod buttons;
mod dialogs;
mod fields;
mod files;
mod layout;
mod menus;
mod page;
mod shell;
mod status;
mod symbols;
mod toolbar;

pub use appkit::surface;
pub use dialogs::ContentDialog;
pub use gpui_winui::*;
pub use layout::{ScrollViewHandle, scroll_handle};
pub use menus::{
    FlyoutHandle, MenuFlyout, MenuFlyoutItem, MenuFlyoutItemBase, MenuFlyoutSeparator, MenuFlyoutSubItem,
    ToggleMenuFlyoutItem,
};
pub use page::{
    HAS_MICA, LIST, MONO, SETTINGS_WINDOW, SMALL, TEXT, TITLE, answers, fact, hairline, in_order, setting_row,
    title_bar, titlebar,
};
pub use symbols::FontIcon;
pub use toolbar::window_panes;

use gpui::{App, Application, Entity, Global, Render, Window, WindowOptions};

use gpui_winui::{
    SystemBackdrop,
    theme::{AccentColors, Color},
};
use native_theme_gpui::{
    ThemeSubscription,
    native_theme::{PartStated, Scheme, Stroke, Theme, detect::invalidate_caches},
};

/// With the icons that the library draws in its components.
pub fn application() -> Application {
    gpui_platform::application().with_assets(gpui_kit_assets::Assets)
}

/// Takes colours and fonts from the system, for the components still of WinUI too.
fn follow_system(cx: &mut App) {
    // The theme of macOS 26 says nothing about this border, and the library wants to know that there is none.
    let theme = Theme::from_system_or_default().with_transform(|theme| {
        theme.status_bar.bar.stroke = Stroke::None;
        theme.status_bar.bar.stated |= PartStated::STROKE;
    });
    let system = theme.context().clone();
    let (shown, other) = match system.scheme {
        Scheme::Dark => (Scheme::Dark, Scheme::Light),
        _ => (Scheme::Light, Scheme::Dark),
    };
    // The one that is shown goes last.
    for scheme in [other, shown] {
        native_theme_gpui::apply(&theme.resolve(&system.clone().with_scheme(scheme)), cx)
            .expect("the theme of macOS has every value");
    }
    // The library gives the line under the mouse the colour of the selected one. Grey as in Finder, they differ.
    let theme = gpui_component::Theme::global_mut(cx);
    let text = theme.foreground;
    theme.sidebar_accent = text.opacity(0.06);
    theme.tokens.sidebar_accent = text.opacity(0.14).into();
    theme.sidebar_accent_foreground = text;
    // And it writes the chosen tab in white, on white.
    theme.tab_active_foreground = text;
    // The chosen one has the background of the window: what is behind is always darker.
    theme.tokens.tab_bar_segmented = gpui::black().opacity(if theme.is_dark() { 0.35 } else { 0.06 }).into();
    let accent = gpui::Rgba::from(theme.primary);
    let [r, g, b] = [accent.r, accent.g, accent.b].map(|part| (part * 255.0).round() as u32);
    let accent = Color::from_argb(0xFF00_0000 | r << 16 | g << 8 | b);
    let shades = AccentColors {
        accent,
        light1: accent,
        light2: accent,
        light3: accent,
        dark1: accent,
        dark2: accent,
        dark3: accent,
    };
    gpui_winui::set_accent_colors(Some(shades), cx);
}

pub fn init(cx: &mut App) {
    gpui_winui::init(cx);
    gpui_component::init(cx);
    menus::init(cx);
    follow_system(cx);
}

/// Kept until the program ends: without it the theme would stop following the system.
struct Watcher(#[expect(dead_code)] ThemeSubscription);

impl Global for Watcher {}

pub fn open_window<V: Render>(
    mut options: WindowOptions,
    _: bool,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) {
    if let Some(bar) = options.titlebar.as_mut().filter(|bar| bar.appears_transparent) {
        bar.traffic_light_position = Some(shell::LIGHTS);
    }
    let window = gpui_winui::WinUiRoot::open_window(options, SystemBackdrop::Mica, cx, |window, cx| {
        // That of the first window lasts as long as the program.
        if !cx.has_global::<Watcher>() {
            let watcher = native_theme_gpui::on_theme_change(window, cx, |_, _, cx| {
                invalidate_caches();
                follow_system(cx);
            });
            if let Ok(watcher) = watcher {
                cx.set_global(Watcher(watcher));
            }
        }
        build(window, cx)
    });
    window.detach();
}

/// Mica is only of Windows.
pub fn set_mica_alt(_: bool, _: &mut Window, _: &mut App) {}
