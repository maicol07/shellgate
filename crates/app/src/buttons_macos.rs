//! The buttons on macOS: those of `gpui-component`.

use gpui::{AnyElement, App, ClickEvent, ElementId, IntoElement, SharedString, Styled, Window, div, prelude::*, px};
use gpui_component::{
    Disableable,
    button::{Button as Push, ButtonGroup, ButtonVariants},
};
use gpui_winui::{common::presenter::Content, icons::glyphs, theme::Thickness};

use crate::{icons_macos::symbol, menus_macos::MenuFlyout};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Plain,
    Accent,
    /// Without a background, until the mouse is on it.
    Subtle,
}

#[derive(IntoElement)]
pub struct Button {
    button: Push,
    look: Look,
    label: Option<SharedString>,
    stretch: bool,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { button: Push::new(id), look: Look::Plain, label: None, stretch: false }
    }

    pub fn content(mut self, content: impl Into<Content>) -> Self {
        self.button = match content.into() {
            Content::Text(text) => self.button.label(text),
            Content::Element(element) => self.button.child(element),
        };
        self
    }

    pub fn accent(mut self) -> Self {
        self.look = Look::Accent;
        self
    }

    pub fn subtle(mut self) -> Self {
        self.look = Look::Subtle;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.button = self.button.disabled(disabled);
        self
    }

    pub fn stretch(mut self, stretch: bool) -> Self {
        self.stretch = stretch;
        self
    }

    pub fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.button = self.button.tab_stop(tab_stop);
        self
    }

    pub fn padding(mut self, padding: Thickness) -> Self {
        self.button = self.button.pl(px(padding.left)).pr(px(padding.right));
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.button = self.button.on_click(handler);
        self
    }

    fn push(self) -> Push {
        let button = match self.look {
            Look::Plain => self.button,
            Look::Accent => self.button.primary(),
            Look::Subtle => self.button.ghost(),
        };
        let button = self.label.into_iter().fold(button, |button, label| button.accessibility_label(label));
        // What it has inside may be taller than a button.
        if self.stretch { button.flex_1().w_full().h_auto().min_h(px(28.0)) } else { button.flex_none() }
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.push()
    }
}

/// A button that stays down.
#[derive(IntoElement)]
pub struct ToggleButton {
    button: Button,
    checked: bool,
}

impl ToggleButton {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { button: Button::new(id), checked: false }
    }

    /// Before `on_change`, which tells the opposite.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.button = self.button.accessibility_label(label);
        self
    }

    pub fn content(mut self, content: impl Into<Content>) -> Self {
        self.button = self.button.content(content);
        self
    }

    pub fn on_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        let checked = self.checked;
        self.button = self.button.on_click(move |_, window, cx| handler(!checked, window, cx));
        self
    }
}

impl RenderOnce for ToggleButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let button = if self.checked { self.button.accent() } else { self.button };
        button.push().toggled(self.checked)
    }
}

fn opens(button: Push, flyout: Option<MenuFlyout>) -> AnyElement {
    let Some(flyout) = flyout else { return button.into_any_element() };
    let opens = flyout.target(|handle, _, _| {
        let handle = handle.clone();
        button.on_click(move |_, window, cx| handle.show(window, cx))
    });
    opens.into_any_element()
}

/// A button that opens a menu.
#[derive(IntoElement)]
pub struct DropDownButton {
    button: Button,
    flyout: Option<MenuFlyout>,
}

impl DropDownButton {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { button: Button::new(id), flyout: None }
    }

    pub fn content(mut self, content: impl Into<Content>) -> Self {
        self.button = self.button.content(content);
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.button = self.button.accessibility_label(label);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.button = self.button.disabled(disabled);
        self
    }

    pub fn flyout(mut self, flyout: MenuFlyout) -> Self {
        self.flyout = Some(flyout);
        self
    }
}

impl RenderOnce for DropDownButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        opens(self.button.push().dropdown_caret(true), self.flyout)
    }
}

/// A button, and another one beside it that opens a menu.
#[derive(IntoElement)]
pub struct SplitButton {
    id: ElementId,
    button: Button,
    more: Button,
    flyout: Option<MenuFlyout>,
}

/// On Windows only this one can have the accent colour.
pub type ToggleSplitButton = SplitButton;

impl SplitButton {
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        let mut more = Button::new("more").accessibility_label(tr!("More"));
        if let Some(arrow) = symbol(glyphs::CHEVRON_DOWN) {
            more.button = more.button.icon(arrow);
        }
        Self { id, button: Button::new("main"), more, flyout: None }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        let look = if checked { Look::Accent } else { Look::Plain };
        (self.button.look, self.more.look) = (look, look);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        (self.button, self.more) = (self.button.disabled(disabled), self.more.disabled(disabled));
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.button = self.button.accessibility_label(label);
        self
    }

    pub fn content(mut self, content: impl Into<Content>) -> Self {
        self.button = self.button.content(content);
        self
    }

    pub fn flyout(mut self, flyout: MenuFlyout) -> Self {
        self.flyout = Some(flyout);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.button = self.button.on_click(move |_, window, cx| handler(window, cx));
        self
    }
}

impl RenderOnce for SplitButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (button, more) = (self.button.push(), self.more.push());
        let Some(flyout) = self.flyout else { return button.into_any_element() };
        // The menu opens below both.
        let id = self.id;
        let group = flyout.target(move |handle, _, _| {
            let handle = handle.clone();
            let more = more.on_click(move |_, window, cx| handle.show(window, cx));
            ButtonGroup::new(id).child(button).child(more)
        });
        div().flex_none().child(group).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Modifiers, Render, TestAppContext, point};

    use super::*;

    struct Buttons {
        clicked: Vec<&'static str>,
    }

    impl Render for Buttons {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let page = cx.entity();
            let note = |name: &'static str| {
                let page = page.clone();
                move |cx: &mut App| page.update(cx, |page, _| page.clicked.push(name))
            };
            let (usual, disabled, toggle, split) = (note("usual"), note("disabled"), note("toggle"), note("split"));
            let item = crate::ui::MenuFlyoutItem::new("Item");
            let split = SplitButton::new("split")
                .content("Split")
                .flyout(MenuFlyout::new("menu").items([item.into()]))
                .on_click(move |_, cx| split(cx));
            let line = |button: AnyElement| div().h(px(40.0)).flex().child(button);
            div()
                .child(line(
                    Button::new("usual").content("Usual").on_click(move |_, _, cx| usual(cx)).into_any_element(),
                ))
                .child(line(
                    Button::new("disabled")
                        .disabled(true)
                        .content("Disabled")
                        .on_click(move |_, _, cx| disabled(cx))
                        .into_any_element(),
                ))
                .child(line(
                    ToggleButton::new("toggle")
                        .content("Toggle")
                        .on_change(move |on, _, cx| {
                            assert!(on);
                            toggle(cx)
                        })
                        .into_any_element(),
                ))
                .child(line(split.into_any_element()))
        }
    }

    #[gpui::test]
    fn only_enabled_buttons_answer(cx: &mut TestAppContext) {
        cx.update(crate::ui::init);
        let (page, cx) = cx.add_window_view(|_, _| Buttons { clicked: Vec::new() });
        for line in 0..4 {
            cx.simulate_click(point(px(20.0), px(40.0 * line as f32 + 14.0)), Modifiers::default());
        }
        page.read_with(cx, |page, _| assert_eq!(page.clicked, ["usual", "toggle", "split"]));
    }
}
