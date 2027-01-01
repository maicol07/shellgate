//! The components of the interface, as `expect` and `actual` of Kotlin: here there is what they are, in `windows` and
//! `macos` how each system shows them. The pages are written once, and never ask which system it is.

mod buttons;
mod component;
mod fields;
mod files;
mod layout;
mod page;
mod shell;
mod status;
#[cfg_attr(all(target_os = "macos", not(feature = "winui")), path = "macos/mod.rs")]
#[cfg_attr(not(all(target_os = "macos", not(feature = "winui"))), path = "windows/mod.rs")]
mod system;

pub use buttons::{Button, DropDownButton, HyperlinkButton, SplitButton};
use component::component;
pub use fields::{
    CheckBox, ComboBox, NumberBox, PasswordBox, RadioButtons, SearchBox, SuggestBox, TextBox, ToggleSwitch,
};
pub use files::{FileList, Order};
pub use layout::{ScrollViewer, SelectorBar};
pub use page::{
    Expander, ListGroup, ListStyle, Panel, Scope, Scopes, SettingsCard, SettingsExpander, SettingsGroup, SettingsIcon,
};
pub use shell::{Body, Handler, Header, Picture, Place, Screen, Shell, Sidebar, Tab, TabIcon, Tabs};
pub use status::{InfoBar, InfoBarSeverity, ProgressBar, ProgressRing, ToolTip, ToolTipExt};
pub use system::*;
