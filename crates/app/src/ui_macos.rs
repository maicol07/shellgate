//! What the components of `gpui-component` need on macOS. The files `*_macos.rs` give them the names and the methods
//! that the pages use for those of `gpui-winui`: the look and the behaviour are those of the library.

use gpui::{App, Application, Entity, Global, Render, Styled, Task, Window, WindowHandle, WindowOptions, px};
use gpui_component::{Root, TitleBar};
use gpui_winui::{
    SystemBackdrop,
    theme::{AccentColors, Color},
};
use native_theme_gpui::{
    ThemeSubscription,
    native_theme::{PartStated, Scheme, Stroke, Theme, detect::invalidate_caches},
};

/// The height of the title bar, and of the space for its buttons above the sidebar.
pub const BAR: f32 = 40.0;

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
    crate::menus_macos::init(cx);
    follow_system(cx);
}

/// Kept until the program ends: without it the theme would stop following the system.
struct Watcher(#[expect(dead_code)] ThemeSubscription);

impl Global for Watcher {}

pub struct WinUiRoot;

impl WinUiRoot {
    pub fn open_window<V: Render>(
        options: WindowOptions,
        backdrop: SystemBackdrop,
        cx: &mut App,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Task<gpui::Result<WindowHandle<Root>>> {
        gpui_winui::WinUiRoot::open_window(options, backdrop, cx, |window, cx| {
            let watcher = native_theme_gpui::on_theme_change(window, cx, |_, _, cx| {
                invalidate_caches();
                follow_system(cx);
            });
            if let Ok(watcher) = watcher {
                cx.set_global(Watcher(watcher));
            }
            build(window, cx)
        })
    }

    pub fn set_backdrop(backdrop: SystemBackdrop, window: &mut Window, cx: &mut App) {
        gpui_winui::WinUiRoot::set_backdrop(backdrop, window, cx);
    }
}

/// The title bar. It leaves room for the buttons of the window, unless they are on the sidebar.
pub fn title_bar(beside_sidebar: bool) -> TitleBar {
    let bar = TitleBar::new().h(px(BAR)).border_0().bg(gpui::transparent_black());
    if beside_sidebar { bar.pl(px(0.0)) } else { bar }
}
