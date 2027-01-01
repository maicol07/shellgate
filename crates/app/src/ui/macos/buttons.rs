//! The buttons on macOS: those of `gpui-component`. They are in every list, where those of AppKit would follow the
//! scroll late.

use gpui::{AnyElement, App, IntoElement, RenderOnce, SharedString, Styled, Window, div, prelude::*, px};
use gpui_component::{
    Disableable,
    button::{Button as Push, ButtonGroup, ButtonVariants},
};
use gpui_winui::icons::glyphs;

use super::symbols::symbol;
use crate::ui::{
    Button, DropDownButton, HyperlinkButton, MenuFlyout, SplitButton, ToggleButton,
    buttons::{Content, Look},
};

fn with(button: Push, content: Content, label: SharedString, look: Look) -> Push {
    let button = match content {
        Content::Text(text) if text.is_empty() => button,
        Content::Text(text) => button.label(text),
        Content::Element(element) => button.child(element),
    };
    let button = if label.is_empty() { button } else { button.accessibility_label(label) };
    match look {
        Look::Plain => button,
        Look::Accent => button.primary(),
        Look::Subtle => button.ghost(),
    }
}

fn accent(is_accent: bool) -> Look {
    if is_accent { Look::Accent } else { Look::Plain }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let button = Push::new(self.id).disabled(self.disabled).tab_stop(self.tab_stop);
        let button = with(button, self.content, self.accessibility_label, self.look)
            .when_some(self.padding, |button, padding| button.pl(px(padding.left)).pr(px(padding.right)))
            .when_some(self.click, |button, click| button.on_click(move |event, window, cx| click(event, window, cx)));
        // What it has inside may be taller than a button.
        if self.stretch { button.flex_1().w_full().h_auto().min_h(px(28.0)) } else { button.flex_none() }
    }
}

impl RenderOnce for ToggleButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (on_change, checked) = (self.on_change, self.checked);
        with(Push::new(self.id), self.content, self.accessibility_label, accent(checked))
            .flex_none()
            .toggled(checked)
            .on_click(move |_, window, cx| on_change(!checked, window, cx))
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

impl RenderOnce for DropDownButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let button = Push::new(self.id).disabled(self.disabled).flex_none().dropdown_caret(true);
        opens(with(button, self.content, self.accessibility_label, Look::Plain), self.flyout)
    }
}

impl RenderOnce for HyperlinkButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let link = Push::new(self.id).link().flex_none().px_0().label(self.text);
        link.on_click(move |_, _, cx| cx.open_url(&self.address))
    }
}

impl RenderOnce for SplitButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (on_click, look) = (self.on_click, accent(self.accent));
        let button = Push::new("main").disabled(self.disabled).flex_none();
        let button = with(button, self.content, self.accessibility_label, look)
            .on_click(move |_, window, cx| on_click((), window, cx));
        let Some(flyout) = self.flyout else { return button.into_any_element() };
        let more = Push::new("more").disabled(self.disabled).flex_none();
        let more = with(more, Content::default(), tr!("More"), look)
            .when_some(symbol(glyphs::CHEVRON_DOWN), |more, arrow| more.icon(arrow));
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
    use crate::ui::MenuFlyoutItem;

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
            let item = MenuFlyoutItem::new("Item");
            let split = SplitButton::new("split")
                .content("Split")
                .flyout(MenuFlyout::new("menu").items([item.into()]))
                .on_click(move |_, _, cx| split(cx));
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
