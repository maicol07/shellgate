//! The fields of AppKit, and the marks and choices, which are of `gpui-component`: native ones would follow the scroll late.

use gpui::{
    App, Div, IntoElement, ParentElement, Refineable, RenderOnce, SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_component::{
    Disableable,
    checkbox::Checkbox,
    radio::{Radio, RadioGroup},
};
use objc2::rc::Retained;
use objc2_app_kit::{
    NSComboBox, NSControl, NSControlStateValueOff, NSControlStateValueOn, NSMenuItem, NSPopUpButton, NSSearchField,
    NSSecureTextField, NSSwitch, NSTextField,
};
use objc2_foundation::{MainThreadMarker, NSString};

use super::appkit::{Event, Native};
use crate::{
    ui::{
        CheckBox, ComboBox, Handler, NumberBox, PasswordBox, RadioButtons, SearchBox, SuggestBox, TextBox, ToggleSwitch,
    },
    widgets::Colors,
};

/// The height of a text of more lines.
const LINES: f32 = 96.0;
/// The width of a number.
const NUMBER: f32 = 96.0;

/// What a field is about, above it.
fn under(header: SharedString, field: impl IntoElement) -> Div {
    let header = (!header.is_empty()).then(|| div().text_size(px(12.0)).child(header));
    div().flex().flex_col().gap(px(6.0)).children(header).child(field)
}

fn about(description: SharedString, cx: &App) -> Option<Div> {
    let text = || div().text_size(px(11.0)).text_color(Colors::of(cx).secondary);
    (!description.is_empty()).then(|| text().child(description))
}

/// Tells what `read` finds when the control does its action.
pub(super) fn on_action<T: 'static>(
    native: &Native,
    read: impl Fn(&NSControl) -> T + 'static,
    tell: Handler<T>,
    window: &Window,
    cx: &App,
) {
    let read = move |event: &Event, control: &NSControl| matches!(event, Event::Acted).then(|| read(control));
    native.on_event(read, move |value, window, cx| tell(value, window, cx), window, cx);
}

fn written(control: &NSControl) -> SharedString {
    control.stringValue().to_string().into()
}

impl RenderOnce for ToggleSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let switch = Native::of(self.id, window, cx, |main| Retained::into_super(NSSwitch::new(main)));
        let Some(native) = switch else { return div() };
        let switch = native.control.downcast_ref::<NSSwitch>().expect("it was made as a switch");
        if native.is_settled() && (switch.state() == NSControlStateValueOn) != self.is_on {
            switch.setState(if self.is_on { NSControlStateValueOn } else { NSControlStateValueOff });
        }
        switch.setEnabled(!self.disabled);
        native.label(if self.accessibility_label.is_empty() { &self.header } else { &self.accessibility_label });
        let read = |control: &NSControl| {
            control.downcast_ref::<NSSwitch>().is_some_and(|switch| switch.state() == NSControlStateValueOn)
        };
        on_action(&native, read, self.on_change, window, cx);
        let header = (!self.header.is_empty()).then(|| div().text_size(px(13.0)).child(self.header));
        div().flex().items_center().justify_between().gap(px(12.0)).children(header).child(native.element(None, cx))
    }
}

impl RenderOnce for ComboBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let list = Native::of(self.id, window, cx, |main| {
            Retained::into_super(Retained::into_super(NSPopUpButton::new(main)))
        });
        let (Some(native), Some(main)) = (list, MainThreadMarker::new()) else { return div() };
        let list = native.control.downcast_ref::<NSPopUpButton>().expect("it was made as a list");
        let shown = list.itemTitles();
        let is_same = shown.len() == self.choices.len()
            && shown.iter().zip(&self.choices).all(|(shown, choice)| shown.to_string() == choice.as_ref());
        if !is_same && let Some(menu) = list.menu() {
            menu.removeAllItems();
            // The method of the list would drop those with the same name.
            for choice in &self.choices {
                let item = NSMenuItem::new(main);
                item.setTitle(&NSString::from_str(choice));
                menu.addItem(&item);
            }
        }
        let wanted = self.selected_index.map_or(-1, |index| index as isize);
        if native.is_settled() && list.indexOfSelectedItem() != wanted {
            list.selectItemAtIndex(wanted);
        }
        native.label(if self.accessibility_label.is_empty() { &self.header } else { &self.accessibility_label });
        let read = |control: &NSControl| {
            let index = control.downcast_ref::<NSPopUpButton>().map(|list| list.indexOfSelectedItem());
            index.and_then(|index| usize::try_from(index).ok())
        };
        on_action(&native, read, self.on_selection_changed, window, cx);
        let (width, is_wide) = (self.width, self.stretch);
        let list = native.element(Some(width), cx);
        under(self.header, if is_wide { list.w_full() } else { list })
    }
}

fn write(native: &Native, text: &str) {
    // While the user writes, the page is late: its text would take the place of the new one.
    if native.is_settled() && written(&native.control) != text {
        native.control.setStringValue(&NSString::from_str(text));
    }
}

/// What the fields have in common.
fn text(native: &Native, text: &str, on_change: Handler<SharedString>, window: &Window, cx: &App) {
    write(native, text);
    let read = |event: &Event, control: &NSControl| matches!(event, Event::Typed).then(|| written(control));
    native.on_event(read, move |text, window, cx| on_change(text, window, cx), window, cx);
}

fn placeholder(native: &Native, placeholder: &SharedString) {
    if let Some(field) = native.control.downcast_ref::<NSTextField>() {
        field.setPlaceholderString(Some(&NSString::from_str(placeholder)));
    }
}

/// A long text moves in the line, and Enter does not make another one.
fn one_line(field: &NSTextField) {
    field.setUsesSingleLineMode(true);
}

impl RenderOnce for TextBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let has_lines = self.accepts_return;
        let field = Native::of(self.id, window, cx, |main| {
            let field = NSTextField::textFieldWithString(&NSString::new(), main);
            if !has_lines {
                one_line(&field);
            }
            Retained::into_super(field)
        });
        let Some(native) = field else { return div() };
        placeholder(&native, &self.placeholder);
        text(&native, &self.text, self.on_text_changed, window, cx);
        native.control.setEnabled(!self.disabled);
        native.label(if self.accessibility_label.is_empty() { &self.header } else { &self.accessibility_label });
        let field = native.element(Some(self.width), cx).when(has_lines, |field| field.h(px(LINES)));
        let about = about(self.description, cx);
        let field = if self.width > 0.0 { field } else { field.w_full() };
        under(self.header, field).children(about).when(self.width == 0.0, |field| field.w_full())
    }
}

impl RenderOnce for PasswordBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let field = Native::of(self.id, window, cx, |main| {
            let field = Retained::into_super(NSSecureTextField::new(main));
            one_line(&field);
            Retained::into_super(field)
        });
        let Some(native) = field else { return div() };
        text(&native, &self.password, self.on_password_changed, window, cx);
        native.label(&self.header);
        under(self.header, native.element(None, cx).w_full()).children(about(self.description, cx)).w_full()
    }
}

impl RenderOnce for SearchBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shortcut = gpui::ElementId::from((self.id.clone(), "shortcut"));
        let field = Native::of(self.id, window, cx, |main| {
            let field = Retained::into_super(NSSearchField::new(main));
            one_line(&field);
            Retained::into_super(field)
        });
        let Some(native) = field else { return div() };
        let (handle, searched) = (window.window_handle(), native.clone());
        window.use_keyed_state(shortcut, cx, |_, cx| {
            let app: &mut App = cx;
            app.observe_keystrokes(move |event, window, cx| {
                let keys = &event.keystroke;
                if window.window_handle() == handle && keys.modifiers.platform && ["k", "f"].contains(&&*keys.key) {
                    searched.focus(window, cx);
                }
            })
        });
        placeholder(&native, &self.placeholder);
        text(&native, &self.text, self.on_text_changed, window, cx);
        native.label(&self.accessibility_label);
        div().w_full().child(native.element(None, cx).w_full())
    }
}

impl RenderOnce for CheckBox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_change;
        let check = Checkbox::new(self.id)
            .checked(self.checked)
            .disabled(self.disabled)
            .on_change(move |on, window, cx| on_change(*on, window, cx));
        let check = if self.content.is_empty() { check } else { check.label(self.content) };
        let check = if self.accessibility_label.is_empty() {
            check
        } else {
            check.accessibility_label(self.accessibility_label)
        };
        let mut check = check;
        check.style().refine(&self.style);
        check
    }
}

/// The number in a field, if it can be one.
fn number(text: &str, minimum: u32, maximum: u32) -> Option<u32> {
    text.trim().parse().ok().filter(|number| (minimum..=maximum).contains(number))
}

impl RenderOnce for NumberBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let field = Native::of(self.id, window, cx, |main| {
            let field = NSTextField::textFieldWithString(&NSString::new(), main);
            one_line(&field);
            sends_when_left(&field, true);
            Retained::into_super(field)
        });
        let Some(native) = field else { return div() };
        let (minimum, maximum) = (self.minimum, self.maximum);
        let shown = number(&written(&native.control), minimum, maximum);
        // What is not a number yet stays while the user writes, and goes when they leave.
        let is_writing = shown.is_none() && native.control.currentEditor().is_some();
        if shown != Some(self.value) && !is_writing {
            write(&native, &self.value.to_string());
        }
        let on_change = self.on_value_changed;
        let read = move |event: &Event, control: &NSControl| {
            matches!(event, Event::Typed).then(|| number(&written(control), minimum, maximum)).flatten()
        };
        native.on_event(read, move |value, window, cx| on_change(value, window, cx), window, cx);
        native.label(&self.header);
        under(self.header, native.element(Some(NUMBER), cx))
    }
}

/// Whether a field does its action also when the user goes elsewhere, and not only with Enter.
fn sends_when_left(field: &NSTextField, sends: bool) {
    if let Some(cell) = field.cell() {
        cell.setSendsActionOnEndEditing(sends);
    }
}

impl RenderOnce for SuggestBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let field = Native::of(self.id, window, cx, |main| {
            let field = Retained::into_super(NSComboBox::new(main));
            one_line(&field);
            sends_when_left(&field, false);
            Retained::into_super(field)
        });
        let Some(native) = field else { return div() };
        let list = native.control.downcast_ref::<NSComboBox>().expect("it was made as a list");
        let shown = list.objectValues();
        let is_same = shown.len() == self.suggestions.len()
            && shown.iter().zip(&self.suggestions).all(|(shown, text)| {
                shown.downcast_ref::<NSString>().is_some_and(|shown| shown.to_string() == text.as_ref())
            });
        if !is_same {
            list.removeAllItems();
            for text in &self.suggestions {
                // SAFETY: a string is a value that the list can show.
                unsafe { list.addItemWithObjectValue(&NSString::from_str(text)) };
            }
        }
        write(&native, &self.text);
        placeholder(&native, &self.placeholder);
        native.label(&self.accessibility_label);
        let (on_change, on_submitted, suggestions) = (self.on_text_changed, self.on_submitted, self.suggestions);
        let read = move |event: &Event, control: &NSControl| {
            let text = written(control);
            match event {
                Event::Typed => Some((None, text)),
                Event::Acted => Some((Some(suggestions.iter().position(|s| *s == text)), text)),
                Event::Picked => {
                    // The text may still be the old one.
                    let index = control.downcast_ref::<NSComboBox>()?.indexOfSelectedItem();
                    let index = usize::try_from(index).ok()?;
                    Some((Some(Some(index)), suggestions.get(index)?.clone()))
                }
                Event::Tabbed(_) => None,
            }
        };
        let tell = move |(chosen, text): (Option<Option<usize>>, SharedString), window: &mut Window, cx: &mut App| {
            match chosen {
                Some(index) => on_submitted((index, text), window, cx),
                None => on_change(text, window, cx),
            }
        };
        native.on_event(read, tell, window, cx);
        div().w_full().child(native.element(None, cx).w_full())
    }
}

impl RenderOnce for RadioButtons {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (on_change, choices) = (self.on_change, self.choices.into_iter().map(Radio::from));
        RadioGroup::vertical(self.id)
            .children(choices)
            .selected_index(Some(self.selected))
            .on_change(move |index, window, cx| on_change(*index, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn only_numbers_in_the_limits_are_told() {
        assert_eq!(number(" 22 ", 1, 65535), Some(22));
        for text in ["", "0", "65536", "-1", "2.5", "ssh"] {
            assert_eq!(number(text, 1, 65535), None, "{text}");
        }
    }
}
