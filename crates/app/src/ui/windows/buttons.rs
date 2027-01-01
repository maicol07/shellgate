use gpui::{App, IntoElement, RenderOnce, Window, prelude::*};
use gpui_winui::{self as win, common::presenter::Content as Shown, theme::Thickness};

use super::with;
use crate::ui::{
    Button, DropDownButton, HyperlinkButton, SplitButton, ToggleButton,
    buttons::{Content, Look},
};

fn shown(content: Content) -> Shown {
    match content {
        Content::Text(text) => text.into(),
        Content::Element(element) => element.into(),
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let button = win::Button::new(self.id)
            .content(shown(self.content))
            .disabled(self.disabled)
            .stretch(self.stretch)
            .tab_stop(self.tab_stop);
        let button = match self.look {
            Look::Plain => button,
            Look::Accent => button.accent(),
            Look::Subtle => button.subtle(),
        };
        with(button, self.accessibility_label, |button, label| button.accessibility_label(label))
            .when_some(self.padding, |button, p| button.padding(Thickness::new(p.left, p.top, p.right, p.bottom)))
            .when_some(self.click, |button, click| button.on_click(move |event, window, cx| click(event, window, cx)))
    }
}

impl RenderOnce for ToggleButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (on_change, checked) = (self.on_change, self.checked);
        let button = win::ToggleButton::new(self.id)
            .content(shown(self.content))
            .checked(checked)
            .on_change(move |_, window, cx| on_change(!checked, window, cx));
        with(button, self.accessibility_label, |button, label| button.accessibility_label(label))
    }
}

impl RenderOnce for DropDownButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let button = win::DropDownButton::new(self.id).content(shown(self.content)).disabled(self.disabled);
        with(button, self.accessibility_label, |button, label| button.accessibility_label(label))
            .when_some(self.flyout, |button, flyout| button.flyout(flyout))
    }
}

impl RenderOnce for SplitButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_click = self.on_click;
        // The library has an accent style only for the one that stays down.
        if self.accent {
            let button = win::ToggleSplitButton::new(self.id)
                .checked(true)
                .content(shown(self.content))
                .disabled(self.disabled)
                .on_click(move |window, cx| on_click((), window, cx));
            let button = with(button, self.accessibility_label, |button, label| button.accessibility_label(label));
            return button.when_some(self.flyout, |button, flyout| button.flyout(flyout)).into_any_element();
        }
        let button = win::SplitButton::new(self.id)
            .content(shown(self.content))
            .disabled(self.disabled)
            .on_click(move |window, cx| on_click((), window, cx));
        let button = with(button, self.accessibility_label, |button, label| button.accessibility_label(label));
        button.when_some(self.flyout, |button, flyout| button.flyout(flyout)).into_any_element()
    }
}

impl RenderOnce for HyperlinkButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let link = win::HyperlinkButton::new(self.id).padding(Thickness::uniform(0.0));
        link.content(self.text).navigate_uri(self.address)
    }
}
