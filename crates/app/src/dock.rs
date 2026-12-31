//! The Windows Terminal window that stays inside this one, in its own tab.
//!
//! It is still a window of another program: this one owns it, takes off its borders and keeps it over the page. It has
//! a tab of its own because it covers whatever is drawn under it, menus and dialogs included.

use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Bounds, Context, IntoElement, ParentElement, Pixels, SharedString, Styled, Task, Window, canvas, div,
    prelude::*, px,
};
use gpui_winui::{InfoBar, InfoBarAction, InfoBarSeverity, icons::glyphs};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use shellgate_core::{LAST_WINDOW, Opener, Terminal, TerminalError, Workspace, shared_window_settings};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::ClientToScreen,
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                EnumWindows, GWL_STYLE, GWLP_HWNDPARENT, GetClassNameW, GetWindowLongPtrW, GetWindowRect, IsIconic,
                IsWindow, IsWindowVisible, IsZoomed, PostMessageW, SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE,
                SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
                SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
                ShowWindowAsync, WM_CLOSE, WS_CAPTION, WS_MAXIMIZEBOX, WS_THICKFRAME,
            },
        },
    },
    core::BOOL,
};

use crate::{hub::Hub, tabs::button};

/// The id of the tab of the terminal, which no entry of a vault has.
pub const DOCK: &str = "shellgate:terminal";
/// The class of the windows of Windows Terminal, in all its versions.
const TERMINAL: &str = "CASCADIA_HOSTING_WINDOW_CLASS";
const BORDERS: isize = (WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0) as isize;
/// How long Windows Terminal may take to open its window.
const START: Duration = Duration::from_secs(30);
const SEARCH: Duration = Duration::from_millis(50);
/// How often to check that the window is still there, and in its place.
const CHECK: Duration = Duration::from_millis(300);

/// A window of any program. Not an `HWND`, which cannot go to another thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Handle(isize);

impl Handle {
    fn raw(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    // SAFETY of all these calls: they accept any handle, even of a window that is gone, and the pointers are to locals.

    fn is_alive(self) -> bool {
        unsafe { IsWindow(Some(self.raw())) }.as_bool()
    }

    /// Makes the window a part of `owner`. It waits for the other program: never on the thread of the interface.
    fn attach(self, owner: Self) {
        unsafe {
            if IsZoomed(self.raw()).as_bool() {
                let _ = ShowWindow(self.raw(), SW_RESTORE);
            }
            let style = GetWindowLongPtrW(self.raw(), GWL_STYLE);
            SetWindowLongPtrW(self.raw(), GWL_STYLE, style & !BORDERS);
            SetWindowLongPtrW(self.raw(), GWLP_HWNDPARENT, owner.0);
        }
        self.redraw_frame();
    }

    /// Makes it a window like the others again. It waits for the other program.
    fn detach(self) {
        unsafe {
            SetWindowLongPtrW(self.raw(), GWLP_HWNDPARENT, 0);
            let style = GetWindowLongPtrW(self.raw(), GWL_STYLE);
            SetWindowLongPtrW(self.raw(), GWL_STYLE, style | BORDERS);
        }
        self.redraw_frame();
        unsafe {
            let _ = ShowWindowAsync(self.raw(), SW_SHOWNOACTIVATE);
        }
    }

    fn redraw_frame(self) {
        let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let _ = unsafe { SetWindowPos(self.raw(), None, 0, 0, 0, 0, flags) };
    }

    /// Shows it over `area` of `owner`, if it is not there already.
    fn place(self, owner: Self, area: Bounds<Pixels>) {
        unsafe {
            if IsIconic(owner.raw()).as_bool() {
                return;
            }
            if IsIconic(self.raw()).as_bool() || IsZoomed(self.raw()).as_bool() {
                let _ = ShowWindowAsync(self.raw(), SW_SHOWNOACTIVATE);
            }
            let mut origin = POINT::default();
            let mut now = RECT::default();
            if !ClientToScreen(owner.raw(), &mut origin).as_bool() || GetWindowRect(self.raw(), &mut now).is_err() {
                return;
            }
            let wanted = on_screen(area, GetDpiForWindow(owner.raw()) as f32 / 96.0, origin);
            if now == wanted && IsWindowVisible(self.raw()).as_bool() {
                return;
            }
            let flags = SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | SWP_SHOWWINDOW;
            let (width, height) = (wanted.right - wanted.left, wanted.bottom - wanted.top);
            let _ = SetWindowPos(self.raw(), None, wanted.left, wanted.top, width, height, flags);
        }
    }

    fn hide(self) {
        unsafe {
            if IsWindowVisible(self.raw()).as_bool() {
                let _ = ShowWindowAsync(self.raw(), SW_HIDE);
            }
        }
    }

    fn focus(self) {
        let _ = unsafe { SetForegroundWindow(self.raw()) };
    }

    /// Asks it to close: with more than one tab it asks the user first.
    fn close(self) {
        let _ = unsafe { PostMessageW(Some(self.raw()), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

/// An area of a window in the pixels of the screen, where the content of the window starts at `origin`.
fn on_screen(area: Bounds<Pixels>, scale: f32, origin: POINT) -> RECT {
    let pixel = |value: Pixels| (f32::from(value) * scale).round() as i32;
    RECT {
        left: origin.x + pixel(area.left()),
        top: origin.y + pixel(area.top()),
        right: origin.x + pixel(area.right()),
        bottom: origin.y + pixel(area.bottom()),
    }
}

/// The open windows of Windows Terminal.
fn terminals() -> Vec<Handle> {
    unsafe extern "system" fn add(window: HWND, found: LPARAM) -> BOOL {
        let mut class = [0; 64];
        // SAFETY: `found` is the vector below, which lives as long as the enumeration.
        unsafe {
            let length = GetClassNameW(window, &mut class) as usize;
            if IsWindowVisible(window).as_bool() && String::from_utf16_lossy(&class[..length]) == TERMINAL {
                (*(found.0 as *mut Vec<Handle>)).push(Handle(window.0 as isize));
            }
        }
        true.into()
    }
    let mut found = Vec::new();
    // SAFETY: `add` gets the pointer only during this call.
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut found as isize)) };
    found
}

pub struct Dock {
    owner: Handle,
    window: Option<Handle>,
    /// Whether the user has taken the window out. It keeps its tab, which can bring it back.
    is_out: bool,
    /// Where the page leaves room for it.
    area: Rc<Cell<Bounds<Pixels>>>,
    /// The tab to go back to when it closes.
    before: Option<String>,
    /// Looks for the window, then after it.
    task: Option<Task<()>>,
    /// The settings of Windows Terminal, if they put the other terminals in this window too.
    shared: Option<PathBuf>,
}

impl Dock {
    pub fn new(window: &mut Window, cx: &mut Context<Hub>) -> Self {
        let owner = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => Handle(handle.hwnd.get()),
            other => unreachable!("not a window of Windows: {other:?}"),
        };
        cx.observe_window_bounds(window, |hub, _, _| hub.place_terminal()).detach();
        // The user comes back here after a change of the settings.
        cx.observe_window_activation(window, |hub, window, cx| {
            if window.is_window_active() {
                hub.dock.shared = shared_window_settings();
                cx.notify();
            }
        })
        .detach();
        let hub = cx.weak_entity();
        // Windows closes the windows of an owner together with it.
        window.on_window_should_close(cx, move |_, cx| {
            let _ = hub.update(cx, |hub, _| hub.dock.release());
            true
        });
        Self {
            owner,
            window: None,
            is_out: false,
            area: Rc::default(),
            before: None,
            task: None,
            shared: shared_window_settings(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.window.is_some()
    }

    /// Leaves the window on the desktop, with what runs in it.
    fn release(&mut self) {
        self.task = None;
        if let Some(window) = self.window.take().filter(|_| !self.is_out) {
            window.detach();
        }
    }
}

impl Hub {
    /// Only Windows Terminal can stay in the window of this program.
    fn docks(&self) -> bool {
        self.settings.dock_terminal && self.settings.terminal == Terminal::WindowsTerminal
    }

    /// Opens a tab of the chosen terminal, in the window of this program if the user wants it.
    pub fn in_terminal(
        &mut self,
        open: impl FnOnce(&Opener, &Workspace) -> Result<(), TerminalError>,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        let catalog = self.catalog.clone()?;
        if !self.docks() {
            return open(&self.settings.opener(LAST_WINDOW), catalog.workspace()).err().map(|e| e.to_string().into());
        }
        let opener = self.settings.opener(&format!("shellgate-{}", std::process::id()));
        let before = terminals();
        if let Err(error) = open(&opener, catalog.workspace()) {
            return Some(error.to_string().into());
        }
        match self.dock.window {
            Some(_) => self.show_terminal(cx),
            None if self.dock.task.is_none() => self.dock.task = Some(Self::follow(self.dock.owner, before, cx)),
            None => {}
        }
        None
    }

    /// Takes in the window that opens, and looks after it until it closes.
    fn follow(owner: Handle, before: Vec<Handle>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |hub, cx| {
            let start = Instant::now();
            // ponytail: Windows Terminal does not tell which window has a name, so one that the user opens in the same
            // instant may be taken instead. The tab can put it out again.
            let window = loop {
                match terminals().into_iter().find(|w| !before.contains(w)) {
                    Some(window) => break window,
                    None if start.elapsed() > START => {
                        let _ = hub.update(cx, |hub, _| hub.dock.task = None);
                        return;
                    }
                    None => cx.background_executor().timer(SEARCH).await,
                }
            };
            cx.background_spawn(async move { window.attach(owner) }).await;
            let _ = hub.update(cx, |hub, cx| {
                (hub.dock.window, hub.dock.is_out) = (Some(window), false);
                hub.show_terminal(cx);
            });
            while window.is_alive() {
                if hub.update(cx, |hub, _| hub.place_terminal()).is_err() {
                    return;
                }
                cx.background_executor().timer(CHECK).await;
            }
            let _ = hub.update(cx, |hub, cx| {
                (hub.dock.window, hub.dock.task) = (None, None);
                if hub.tab.as_deref() == Some(DOCK) {
                    let before = hub.dock.before.take().filter(|id| hub.tabs.iter().any(|t| t.id == *id));
                    hub.enter_tab(before, None, cx);
                }
                cx.notify();
            });
        })
    }

    /// Goes to the tab of the terminal, unless it is in its own window. It keeps the error that is shown.
    fn show_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(window) = self.dock.window.filter(|_| !self.dock.is_out) else { return };
        if self.tab.as_deref() != Some(DOCK) {
            self.dock.before.clone_from(&self.tab);
            let error = self.error.take();
            self.enter_tab(Some(DOCK.into()), None, cx);
            self.error = error;
        }
        window.focus();
    }

    /// Whether the terminal has to be on the screen: a question of the synchronization would stay under it.
    fn is_terminal_shown(&self) -> bool {
        self.tab.as_deref() == Some(DOCK) && !self.dock.is_out && (self.questions.is_empty() || self.syncing)
    }

    fn place_terminal(&self) {
        let Some(window) = self.dock.window.filter(|_| !self.dock.is_out) else { return };
        let area = self.dock.area.get();
        match self.is_terminal_shown() {
            true if area.size.width > px(0.0) => window.place(self.dock.owner, area),
            true => {}
            false => window.hide(),
        }
    }

    pub fn close_terminal(&mut self, cx: &mut Context<Self>) {
        // It has to be visible to ask for a confirmation.
        self.show_terminal(cx);
        if let Some(window) = self.dock.window {
            window.close();
        }
    }

    pub fn move_terminal(&mut self, is_out: bool, cx: &mut Context<Self>) {
        let (Some(window), owner) = (self.dock.window, self.dock.owner) else { return };
        let work = cx.background_spawn(async move { if is_out { window.detach() } else { window.attach(owner) } });
        // While it goes out, nothing must put it back in its place.
        self.dock.is_out = true;
        cx.spawn(async move |hub, cx| {
            work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.dock.is_out = is_out;
                hub.show_terminal(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Warns that terminals opened elsewhere may end up in the window of this program.
    pub fn shared_bar(&self) -> Option<InfoBar> {
        let file = self.dock.shared.clone().filter(|_| self.docks())?;
        let open = InfoBarAction::button(tr!("Open its settings file"), move |_, _| {
            let _ = std::process::Command::new("explorer.exe").arg(&file).spawn();
        });
        let bar = InfoBar::new("shared-terminal")
            .severity(InfoBarSeverity::Warning)
            .title(tr!("Other terminals may end up in this window"))
            .message(tr!(
                "Windows Terminal opens new instances as tabs of the last window. In its settings, under Startup, choose “Create a new window” as the new instance behavior, or write “useNew” as windowingBehavior in the file."
            ))
            .action(open);
        Some(bar.closable(false).open(true))
    }

    /// The tab of the terminal, if it is the one that is shown.
    pub fn dock_page(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // As soon as another tab is chosen, without waiting for the next check.
        self.place_terminal();
        if self.tab.as_deref() != Some(DOCK) {
            return None;
        }
        let is_out = self.dock.is_out;
        let (icon, label) = match is_out {
            true => (glyphs::PIN, tr!("Bring it back here")),
            false => (glyphs::UNPIN, tr!("Move to its own window")),
        };
        let switch = button("move-terminal", icon, label).on_click(cx.listener(move |hub, _, _, cx| {
            hub.move_terminal(!is_out, cx);
        }));
        let error = self.error_bar(cx).map(|e| div().px(px(24.0)).pb(px(8.0)).child(e));
        let content = match is_out {
            true => div().p(px(24.0)).child(tr!("The terminal is in its own window.")),
            false => {
                let (area, hub) = (self.dock.area.clone(), cx.weak_entity());
                let measure = canvas(
                    move |bounds, _, cx| {
                        if area.replace(bounds) != bounds {
                            let _ = hub.update(cx, |hub, _| hub.place_terminal());
                        }
                    },
                    |_, _, _, _| {},
                );
                div().child(measure.size_full())
            }
        };
        let page = div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex().justify_end().px(px(8.0)).py(px(6.0)).child(switch))
            .children(error)
            .child(content.flex_1().min_h(px(0.0)));
        Some(page.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn an_area_becomes_pixels_of_the_screen() {
        let area = Bounds::new(point(px(10.0), px(40.0)), size(px(100.0), px(50.0)));
        let origin = POINT { x: -1920, y: 5 };
        let expected = RECT { left: -1905, top: 65, right: -1755, bottom: 140 };
        assert_eq!(on_screen(area, 1.5, origin), expected);
    }
}
