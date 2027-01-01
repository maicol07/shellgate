//! The components of the interface. On Windows they are those of WinUI; on macOS, those of `gpui-component` take their
//! place, with the same names and methods, so that the pages are written once.

pub use gpui_winui::*;

#[cfg(target_os = "macos")]
pub use crate::{
    icons_macos::FontIcon,
    ui_macos::{WinUiRoot, application, init},
};

#[cfg(not(target_os = "macos"))]
pub use gpui_platform::application;
