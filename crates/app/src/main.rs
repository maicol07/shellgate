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
mod dock;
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

use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_winui::WinUiRoot;
use shellgate_core::Settings;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--approve") {
        return agents::ask();
    }
    gpui_platform::application().run(|cx: &mut App| {
        gpui_winui::init(cx);
        cx.set_reduce_motion(motion::is_reduced());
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
        let backdrop = settings::backdrop(settings.mica_alt);
        WinUiRoot::open_window(options, backdrop, cx, |window, cx| cx.new(|cx| hub::Hub::new(window, cx))).detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path};

    /// The variables of a text, such as `%{name}`.
    fn variables(text: &str) -> BTreeSet<&str> {
        text.split("%{").skip(1).filter_map(|part| part.split_once('}')).map(|(name, _)| name).collect()
    }

    #[test]
    fn english_needs_no_file() {
        assert_eq!(rust_i18n::t!("Open %{name}", locale = "en", name = "a.b"), "Open a.b");
        assert_eq!(rust_i18n::t!("Open %{name}", locale = "it", name = "a.b"), "Apri a.b");
        let unknown = "an unknown setting";
        assert_eq!([rust_i18n::t!(unknown, locale = "en"), rust_i18n::t!(unknown, locale = "it")], [unknown; 2]);
    }

    #[test]
    fn every_text_is_translated() {
        let mut found = 0;
        for file in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap() {
            let source = std::fs::read_to_string(file.unwrap().path()).unwrap();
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
