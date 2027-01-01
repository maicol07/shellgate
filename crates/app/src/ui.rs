//! The components of the interface. On Windows they are those of WinUI; on macOS, those of `gpui-component` take their
//! place, with the same names and methods, so that the pages are written once.

pub use gpui_winui::*;

#[cfg(target_os = "macos")]
pub use crate::{
    buttons_macos::{Button, DropDownButton, SplitButton, ToggleButton, ToggleSplitButton},
    dialogs_macos::ContentDialog,
    icons_macos::FontIcon,
    menus_macos::{
        FlyoutHandle, MenuFlyout, MenuFlyoutItem, MenuFlyoutItemBase, MenuFlyoutSeparator, MenuFlyoutSubItem,
        ToggleMenuFlyoutItem,
    },
    sidebar_macos::{NavigationView, NavigationViewItem, NavigationViewMenuItem},
    ui_macos::{WinUiRoot, application, init, title_bar},
};

#[cfg(not(target_os = "macos"))]
pub use gpui_platform::application;
