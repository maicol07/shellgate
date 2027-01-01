//! The menu bar of macOS and its shortcuts.

use gpui::{App, AppContext, KeyBinding, Menu, MenuItem, PromptLevel, SharedString, actions};
use shellgate_core::{InstallError, install_command};

actions!(shellgate, [OpenSettings, InstallCommand, Quit, Hide, HideOthers, CloseWindow, Minimize]);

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
    cx.on_action(|_: &InstallCommand, cx| cx.defer(link_command));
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

/// Installs the `shellgate` command, then says how it went.
fn link_command(cx: &mut App) {
    // The request of macOS may take the focus away, so the window is chosen before.
    let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else { return };
    let work = cx.background_spawn(async { install_command() });
    cx.spawn(async move |cx| {
        let (level, title, detail) = match work.await {
            Ok(true) => {
                (PromptLevel::Info, tr!("The command is installed"), tr!("Write shellgate in a new terminal window."))
            }
            Ok(false) => return,
            Err(error) => (PromptLevel::Warning, tr!("The command is not installed"), explain(&error)),
        };
        let answer = window.update(cx, |_, window, cx| window.prompt(level, &title, Some(&detail), &["OK"], cx));
        if let Ok(answer) = answer {
            let _ = answer.await;
        }
    })
    .detach();
}

fn explain(error: &InstallError) -> SharedString {
    match error {
        InstallError::Temporary => tr!("Move Shellgate to Applications, then open it from there."),
        InstallError::Taken => tr!("There is already another program in /usr/local/bin/shellgate."),
        InstallError::Unreachable => {
            tr!("The link is there, but your user cannot open it: check the permissions of /usr/local/bin.")
        }
        InstallError::Program(_) | InstallError::Failed(_) => error.to_string().into(),
    }
}

/// Writes the menus in the chosen language.
pub fn translate(cx: &App) {
    cx.set_menus([
        Menu::new("Shellgate").items([
            MenuItem::action(tr!("Settings…"), OpenSettings),
            MenuItem::action(tr!("Install the shellgate command…"), InstallCommand),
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
