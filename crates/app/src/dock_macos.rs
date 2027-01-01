//! Terminals open in a window of their own: only Windows Terminal can stay inside this one.

use gpui::{AnyElement, Context, SharedString, Window};
use gpui_winui::InfoBar;
use shellgate_core::{LAST_WINDOW, Opener, TerminalError, Workspace};

use crate::hub::Hub;

/// The id of the tab of the terminal, which is never open here.
pub const DOCK: &str = "shellgate:terminal";

pub struct Dock;

impl Dock {
    pub fn new(_: &mut Window, _: &mut Context<Hub>) -> Self {
        Self
    }

    pub fn is_open(&self) -> bool {
        false
    }
}

impl Hub {
    /// Opens the chosen terminal.
    pub fn in_terminal(
        &mut self,
        open: impl FnOnce(&Opener, &Workspace) -> Result<(), TerminalError>,
        _: &mut Context<Self>,
    ) -> Option<SharedString> {
        let catalog = self.catalog.clone()?;
        open(&self.settings.opener(LAST_WINDOW), catalog.workspace()).err().map(|e| e.to_string().into())
    }

    pub fn close_terminal(&mut self, _: &mut Context<Self>) {}

    pub fn move_terminal(&mut self, _: bool, _: &mut Context<Self>) {}

    pub fn shared_bar(&self) -> Option<InfoBar> {
        None
    }

    pub fn dock_page(&mut self, _: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
}
