#![windows_subsystem = "windows"]

rust_i18n::i18n!("locales", fallback = "en");

/// The text in the chosen language. The English one is also its key in `locales`.
macro_rules! tr {
    ($($all:tt)*) => { gpui::SharedString::from(rust_i18n::t!($($all)*).into_owned()) };
}

mod agents;
mod branches;
mod category;
mod cleanup;
mod details;
#[cfg_attr(not(windows), path = "dock_macos.rs")]
mod dock;
#[cfg_attr(not(windows), path = "exchange_macos.rs")]
mod exchange;
mod files;
mod form;
mod hub;
mod icons;
mod identities;
mod live;
mod log;
mod many;
mod menu;
#[cfg(target_os = "macos")]
mod menu_bar;
mod metrics;
mod motion;
mod ports;
mod project;
mod scripts;
mod services;
mod settings;
mod staging;
mod tabs;
mod team;
mod text;
mod ui;
mod widgets;

/// Opens a folder, or a page with the browser of the user.
const BROWSER: &str = if cfg!(windows) { "explorer.exe" } else { "/usr/bin/open" };

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use shellgate_core::Settings;

/// What every window of the program needs.
fn prepare(cx: &mut App) {
    // Only Windows has the font of the icons. See `assets/symbols/build.py`.
    #[cfg(not(windows))]
    {
        let symbols = include_bytes!("../../../assets/symbols/symbols.ttf");
        cx.text_system().add_fonts(vec![symbols.as_slice().into()]).expect("the font of the icons is valid");
    }
    crate::ui::init(cx);
    cx.set_reduce_motion(motion::is_reduced());
}

fn main() {
    #[cfg(target_os = "macos")]
    shellgate_core::adopt_path();
    if std::env::args().nth(1).as_deref() == Some("--approve") {
        return agents::ask();
    }
    ui::application().run(|cx: &mut App| {
        prepare(cx);
        cx.background_spawn(async { staging::tidy() }).detach();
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
        let settings = Settings::load().unwrap_or_default();
        rust_i18n::set_locale(settings::locale(settings.language));
        #[cfg(target_os = "macos")]
        {
            menu_bar::install(cx);
            cx.activate(true);
        }
        ui::open_window(options, settings.mica_alt, cx, |window, cx| {
            let main = window.window_handle().window_id();
            // The settings may be in another one.
            cx.on_window_closed(move |cx, closed| {
                if closed == main {
                    cx.quit();
                }
            })
            .detach();
            let hub = cx.new(|cx| hub::Hub::new(window, cx));
            #[cfg(target_os = "macos")]
            {
                let hub = hub.downgrade();
                cx.on_action(move |_: &menu_bar::OpenSettings, cx| {
                    let _ = hub.update(cx, |hub, cx| hub.open_settings(cx));
                });
            }
            hub
        });
    });
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path};

    /// The variables of a text, such as `%{name}`.
    fn variables(text: &str) -> BTreeSet<&str> {
        text.split("%{").skip(1).filter_map(|part| part.split_once('}')).map(|(name, _)| name).collect()
    }

    /// The text of every file of a folder, and of those in it.
    fn sources(folder: &Path) -> Vec<String> {
        let paths = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path());
        paths.flat_map(|p| if p.is_dir() { sources(&p) } else { vec![std::fs::read_to_string(p).unwrap()] }).collect()
    }

    #[test]
    fn english_needs_no_file() {
        assert_eq!(rust_i18n::t!("Open %{name}", locale = "en", name = "a.b"), "Open a.b");
        assert_eq!(rust_i18n::t!("Open %{name}", locale = "it", name = "a.b"), "Apri a.b");
        let unknown = "an unknown setting";
        assert_eq!([rust_i18n::t!(unknown, locale = "en"), rust_i18n::t!(unknown, locale = "it")], [unknown; 2]);
    }

    #[test]
    fn every_icon_has_a_drawing() {
        let builder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/symbols/build.py");
        let drawings = std::fs::read_to_string(builder).unwrap();
        for source in sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src")) {
            for part in source.split("glyphs::").skip(1) {
                let name = part.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap();
                // The catalog has the names in another form, such as `GlobalNavButton`.
                let plain = name.replace('_', "").to_lowercase();
                let found = crate::ui::icons::catalog().iter().find(|i| i.name.to_lowercase() == plain);
                if let Some(icon) = found {
                    let code = format!("0x{:04X}: ", u32::from(icon.glyph.char()));
                    assert!(drawings.contains(&code), "{name} is not in assets/symbols/build.py");
                }
            }
        }
    }

    #[test]
    fn every_text_is_translated() {
        let mut found = 0;
        for source in sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src")) {
            // A text with a line break in the source has a backslash, then spaces.
            for part in source.split("tr!(\"").skip(1).filter(|p| !p.starts_with("\")")) {
                let literal = part.split('"').next().unwrap();
                let lines = literal.split("\\\n").enumerate();
                let key: String = lines.map(|(i, l)| if i == 0 { l } else { l.trim_start() }).collect();
                let italian = crate::_rust_i18n_try_translate("it", &key);
                let italian = italian.unwrap_or_else(|| panic!("not translated: {key}"));
                assert_eq!(variables(&key), variables(&italian), "{key}");
                found += 1;
            }
        }
        assert!(found > 150, "only {found}");
    }
}
