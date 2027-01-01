//! The menu bar of macOS and its shortcuts.

use gpui::{App, KeyBinding, Menu, MenuItem, actions};

actions!(shellgate, [OpenSettings, Quit, Hide, HideOthers, CloseWindow, Minimize]);

pub fn install(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    // The window is borrowed while it handles the shortcut.
    cx.on_action(|_: &CloseWindow, cx| {
        cx.defer(|cx| {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        });
    });
    cx.on_action(|_: &Minimize, cx| {
        cx.defer(|cx| {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_, window, _| window.minimize_window());
            }
        });
    });
    cx.bind_keys([
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
    translate(cx);
}

/// Writes the menus in the chosen language.
pub fn translate(cx: &App) {
    cx.set_menus([
        Menu::new("Shellgate").items([
            MenuItem::action(tr!("Settings…"), OpenSettings),
            MenuItem::separator(),
            MenuItem::action(tr!("Hide Shellgate"), Hide),
            MenuItem::action(tr!("Hide the others"), HideOthers),
            MenuItem::separator(),
            MenuItem::action(tr!("Quit Shellgate"), Quit),
        ]),
        Menu::new(tr!("Window"))
            .items([MenuItem::action(tr!("Minimize"), Minimize), MenuItem::action(tr!("Close"), CloseWindow)]),
    ]);
}
