use gpui::{App, IntoElement, Refineable, RenderOnce, Styled, Window};
use gpui_winui as win;

use super::with;
use crate::ui::{
    CheckBox, ComboBox, NumberBox, PasswordBox, RadioButtons, SearchBox, SuggestBox, TextBox, ToggleSwitch,
};

impl RenderOnce for ToggleSwitch {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_change;
        let switch = win::ToggleSwitch::new(self.id)
            .is_on(self.is_on)
            .disabled(self.disabled)
            .on_content(self.on_content)
            .off_content(self.off_content)
            .on_change(move |on, window, cx| on_change(on, window, cx));
        let switch = with(switch, self.header, |switch, header| switch.header(header));
        with(switch, self.accessibility_label, |switch, label| switch.accessibility_label(label))
    }
}

impl RenderOnce for ComboBox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_selection_changed;
        let list = win::ComboBox::new(self.id)
            .items(self.choices)
            .selected_index(self.selected_index)
            .on_selection_changed(move |index, window, cx| on_change(index, window, cx));
        let list = with(list, self.header, |list, header| list.header(header));
        let list = with(list, self.accessibility_label, |list, label| list.accessibility_label(label));
        if self.stretch { list.stretch(true) } else { list.width(self.width) }
    }
}

impl RenderOnce for TextBox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_text_changed;
        let text = win::TextBox::new(self.id)
            .text(self.text)
            .placeholder(self.placeholder)
            .disabled(self.disabled)
            .accepts_return(self.accepts_return)
            .on_text_changed(move |text, window, cx| on_change(text.clone(), window, cx));
        let text = if self.accepts_return { text.wrapping(win::TextWrapping::Wrap).min_height(96.0) } else { text };
        let text = with(text, self.header, |text, header| text.header(header));
        let text = with(text, self.description, |text, about| text.description(about));
        let text = with(text, self.accessibility_label, |text, label| text.accessibility_label(label));
        if self.width > 0.0 { text.width(self.width) } else { text }
    }
}

impl RenderOnce for SearchBox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_text_changed;
        win::AutoSuggestBox::new(self.id)
            .text(self.text)
            .placeholder(self.placeholder)
            .accessibility_label(self.accessibility_label)
            .query_icon(win::icons::glyphs::SEARCH)
            .keyboard_accelerator(win::KeyboardAccelerator::control("K"))
            .on_text_changed(move |text, _, window, cx| on_change(text.clone(), window, cx))
    }
}

impl RenderOnce for PasswordBox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_password_changed;
        let text = win::PasswordBox::new(self.id)
            .header(self.header)
            .password(self.password)
            .on_password_changed(move |text, window, cx| on_change(text.clone(), window, cx));
        with(text, self.description, |text, about| text.description(about))
    }
}

impl RenderOnce for CheckBox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (on_change, checked) = (self.on_change, self.checked);
        let mut check = win::CheckBox::new(self.id)
            .checked(checked)
            .disabled(self.disabled)
            .on_change(move |_, window, cx| on_change(!checked, window, cx));
        check.style().refine(&self.style);
        let check = with(check, self.content, |check, content| check.content(content));
        with(check, self.accessibility_label, |check, label| check.accessibility_label(label))
    }
}

/// Only the native controls of macOS need to know what is behind them.
pub fn surface(_: gpui::Hsla, content: impl IntoElement) -> impl IntoElement {
    content
}

impl RenderOnce for NumberBox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_value_changed;
        let number = win::NumberBox::new(self.id)
            .value(f64::from(self.value))
            .minimum(f64::from(self.minimum))
            .maximum(f64::from(self.maximum))
            .on_value_changed(move |value, window, cx| {
                // An empty box is not a number.
                if !value.is_nan() {
                    on_change(value as u32, window, cx);
                }
            });
        with(number, self.header, |number, header| number.header(header))
    }
}

impl RenderOnce for RadioButtons {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_change;
        win::RadioButtons::new(self.id)
            .items(self.choices)
            .selected_index(Some(self.selected))
            .on_change(move |index, window, cx| on_change(index, window, cx))
    }
}

impl RenderOnce for SuggestBox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (on_change, on_submitted) = (self.on_text_changed, self.on_submitted);
        win::AutoSuggestBox::new(self.id)
            .text(self.text)
            .placeholder(self.placeholder)
            .accessibility_label(self.accessibility_label)
            .update_text_on_select(false)
            .suggestions(self.suggestions)
            .on_text_changed(move |text, reason, window, cx| {
                if reason == win::TextChangeReason::UserInput {
                    on_change(text.clone(), window, cx);
                }
            })
            .on_query_submitted(move |event, window, cx| {
                on_submitted((event.chosen_suggestion, event.query_text.clone()), window, cx);
            })
    }
}
