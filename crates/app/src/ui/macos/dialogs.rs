//! The dialogs on macOS: those of `gpui-component`.

use std::{cell::RefCell, rc::Rc};

use gpui::{AnyElement, App, IntoElement, ParentElement, SharedString, Window, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, Disableable, WindowExt,
    button::{Button, ButtonVariants},
    dialog::{DialogContent, DialogEntrance, DialogFooter, DialogHeader, DialogId, DialogTitle},
};
use gpui_winui::{ContentDialogButton, ContentDialogResult};

use super::appkit::surface;

type OnResult = Rc<dyn Fn(ContentDialogResult, &mut Window, &mut App)>;

/// What the page wants in the dialog now: the library draws it after the page.
#[derive(Default)]
struct Shown {
    title: SharedString,
    content: Option<AnyElement>,
    buttons: [Option<(SharedString, bool)>; 3],
    default: Option<ContentDialogButton>,
    /// Taken by the first answer.
    on_result: Option<OnResult>,
}

#[derive(Default)]
struct State {
    id: Option<DialogId>,
    shown: Rc<RefCell<Shown>>,
}

#[derive(IntoElement)]
pub struct ContentDialog {
    id: &'static str,
    open: bool,
    shown: Shown,
}

impl ContentDialog {
    pub fn new(id: &'static str) -> Self {
        Self { id, open: false, shown: Shown::default() }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.shown.title = title.into();
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.shown.content = Some(content.into_any_element());
        self
    }

    fn button(mut self, index: usize, text: impl Into<SharedString>) -> Self {
        let is_enabled = self.shown.buttons[index].take().is_none_or(|b| b.1);
        self.shown.buttons[index] = Some((text.into(), is_enabled));
        self
    }

    pub fn primary_button_text(self, text: impl Into<SharedString>) -> Self {
        self.button(0, text)
    }

    pub fn secondary_button_text(self, text: impl Into<SharedString>) -> Self {
        self.button(1, text)
    }

    pub fn close_button_text(self, text: impl Into<SharedString>) -> Self {
        self.button(2, text)
    }

    pub fn primary_button_enabled(mut self, enabled: bool) -> Self {
        let text = self.shown.buttons[0].take().map(|b| b.0).unwrap_or_default();
        self.shown.buttons[0] = Some((text, enabled));
        self
    }

    pub fn default_button(mut self, button: ContentDialogButton) -> Self {
        self.shown.default = Some(button);
        self
    }

    pub fn on_result(mut self, handler: impl Fn(ContentDialogResult, &mut Window, &mut App) + 'static) -> Self {
        self.shown.on_result = Some(Rc::new(handler));
        self
    }
}

/// Tells the answer, once.
fn answer(shown: &RefCell<Shown>, result: ContentDialogResult, window: &mut Window, cx: &mut App) {
    let on_result = shown.borrow_mut().on_result.take();
    if let Some(on_result) = on_result {
        on_result(result, window, cx);
    }
}

const RESULTS: [ContentDialogResult; 3] =
    [ContentDialogResult::Primary, ContentDialogResult::Secondary, ContentDialogResult::None];

fn inside(content: DialogContent, shown: &Rc<RefCell<Shown>>, cx: &App) -> DialogContent {
    let mut now = shown.borrow_mut();
    let is_default = |index: usize| match now.default {
        Some(ContentDialogButton::Primary) => index == 0,
        Some(ContentDialogButton::Secondary) => index == 1,
        Some(ContentDialogButton::Close) => index == 2,
        _ => false,
    };
    // The main one is the last, as in the dialogs of macOS.
    let buttons = [2, 1, 0].into_iter().filter_map(|index| {
        let (text, is_enabled) = now.buttons[index].clone()?;
        let shown = shown.clone();
        let button = Button::new(("answer", index)).label(text).disabled(!is_enabled);
        let button = if is_default(index) { button.primary() } else { button };
        Some(button.on_click(move |_, window, cx| answer(&shown, RESULTS[index], window, cx)))
    });
    let footer = DialogFooter::new().children(buttons.collect::<Vec<_>>());
    let body = surface(cx.theme().background, div().children(now.content.take()));
    content.child(DialogHeader::new().child(DialogTitle::new().child(now.title.clone()))).child(body).child(footer)
}

impl RenderOnce for ContentDialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id, cx, |_, _| State::default());
        let shown = state.read(cx).shown.clone();
        let is_open = state.read(cx).id.is_some();
        if self.open {
            *shown.borrow_mut() = self.shown;
        }
        if self.open != is_open {
            let open = self.open;
            // The library cannot be changed while the page is drawn.
            window.defer(cx, move |window, cx| {
                if !open {
                    let id = state.update(cx, |state, _| state.id.take());
                    if let Some(id) = id {
                        window.close_dialog_by_id(id, cx);
                    }
                } else if state.read(cx).id.is_none() {
                    let id = window.open_dialog(cx, move |dialog, _, _| {
                        let (content, enter, closed) = (shown.clone(), shown.clone(), shown.clone());
                        dialog
                            .width(px(480.0))
                            .close_button(false)
                            .overlay_closable(false)
                            .entrance(DialogEntrance::None)
                            .content(move |dialog, _, cx| inside(dialog, &content, cx))
                            // Enter is the default button, which may be the one that changes nothing.
                            .on_ok(move |_, window, cx| {
                                let now = enter.borrow();
                                let index = match now.default {
                                    Some(ContentDialogButton::Primary) => 0,
                                    Some(ContentDialogButton::Secondary) => 1,
                                    Some(ContentDialogButton::Close) => 2,
                                    _ => return false,
                                };
                                let is_enabled = now.buttons[index].as_ref().is_some_and(|b| b.1);
                                drop(now);
                                if is_enabled {
                                    answer(&enter, RESULTS[index], window, cx);
                                }
                                false
                            })
                            // With Escape. The page closes it.
                            .on_cancel(move |_, window, cx| {
                                answer(&closed, ContentDialogResult::None, window, cx);
                                false
                            })
                    });
                    state.update(cx, |state, _| state.id = Some(id));
                }
            });
        }
        gpui::Empty
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Entity, KeyUpEvent, Keystroke, Render, TestAppContext, VisualTestContext};

    use super::*;

    struct Page {
        is_open: bool,
        default: ContentDialogButton,
        is_enabled: bool,
        answers: Vec<ContentDialogResult>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let page = cx.entity();
            ContentDialog::new("dialog")
                .open(self.is_open)
                .title("Title")
                .content("Text")
                .primary_button_text("Delete")
                .primary_button_enabled(self.is_enabled)
                .close_button_text("Cancel")
                .default_button(self.default)
                .on_result(move |result, _, cx| {
                    page.update(cx, |page, cx| {
                        page.is_open = false;
                        page.answers.push(result);
                        cx.notify();
                    })
                })
        }
    }

    fn press(key: &'static str, page: &Entity<Page>, cx: &mut VisualTestContext) {
        page.update(cx, |page, cx| {
            page.is_open = true;
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, cx| assert!(window.has_active_dialog(cx)));
        cx.simulate_keystrokes(key);
        cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse(key).unwrap() });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn the_keyboard_gives_the_right_answer(cx: &mut TestAppContext) {
        cx.update(crate::ui::init);
        let mut page = None;
        let window = cx.add_window(|window, cx| {
            let view = cx.new(|_| Page {
                is_open: false,
                default: ContentDialogButton::Primary,
                is_enabled: true,
                answers: Vec::new(),
            });
            page = Some(view.clone());
            gpui_component::Root::new(view, window, cx)
        });
        let (page, mut cx) = (page.unwrap(), VisualTestContext::from_window(window.into(), cx));
        let cx = &mut cx;

        press("enter", &page, cx);
        press("escape", &page, cx);
        // Where the safe choice is the default one, Enter deletes nothing.
        page.update(cx, |page, _| page.default = ContentDialogButton::Close);
        press("enter", &page, cx);
        page.read_with(cx, |page, _| {
            use ContentDialogResult::{None, Primary};
            assert_eq!(page.answers, [Primary, None, None]);
        });
        cx.update(|window, cx| assert!(!window.has_active_dialog(cx)));

        // A button that is off does not answer, and the dialog stays.
        page.update(cx, |page, _| (page.default, page.is_enabled) = (ContentDialogButton::Primary, false));
        press("enter", &page, cx);
        page.read_with(cx, |page, _| assert_eq!(page.answers.len(), 3));
        cx.update(|window, cx| assert!(window.has_active_dialog(cx)));
    }
}
