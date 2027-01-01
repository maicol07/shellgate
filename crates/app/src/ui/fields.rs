//! What the user fills in or chooses.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, SharedString, StyleRefinement, Styled, Window};

use super::{Handler, component};

component! {
    /// Something that is on or off. macOS does not write which: the switch says it.
    ToggleSwitch {
        header: SharedString,
        on_content: SharedString,
        off_content: SharedString,
        accessibility_label: SharedString,
        ;
        is_on: bool = false,
        disabled: bool = false,
        ;
        on_change: bool,
    }
}

component! {
    /// One of a few choices.
    ComboBox {
        header: SharedString,
        accessibility_label: SharedString,
        selected_index: Option<usize>,
        ;
        choices: Vec<SharedString> = Vec::new(),
        width: f32 = 200.0,
        stretch: bool = false,
        ;
        on_selection_changed: Option<usize>,
    }
}

impl ComboBox {
    pub fn items(self, items: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.choices(items.into_iter().map(Into::into).collect())
    }
}

component! {
    /// A line of text. It takes the whole width, unless it has its own.
    TextBox {
        header: SharedString,
        description: SharedString,
        text: SharedString,
        placeholder: SharedString,
        accessibility_label: SharedString,
        ;
        accepts_return: bool = false,
        width: f32 = 0.0,
        disabled: bool = false,
        ;
        on_text_changed: SharedString,
    }
}

component! {
    /// Takes the keyboard with Cmd+K, or Ctrl+K on Windows.
    SearchBox {
        text: SharedString,
        placeholder: SharedString,
        accessibility_label: SharedString,
        ;
        ;
        on_text_changed: SharedString,
    }
}

component! {
    PasswordBox {
        header: SharedString,
        description: SharedString,
        password: SharedString,
        ;
        ;
        on_password_changed: SharedString,
    }
}

component! {
    /// Something marked, among others.
    CheckBox {
        content: SharedString,
        accessibility_label: SharedString,
        style: StyleRefinement,
        ;
        checked: bool = false,
        disabled: bool = false,
        ;
        on_change: bool,
    }
}

impl Styled for CheckBox {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

component! {
    /// A whole number between two others. What is not one is never told.
    NumberBox {
        header: SharedString,
        ;
        value: u32 = 0,
        minimum: u32 = 0,
        maximum: u32 = u32::MAX,
        ;
        on_value_changed: u32,
    }
}

component! {
    /// One of a few choices, all shown.
    RadioButtons {
        ;
        choices: Vec<SharedString> = Vec::new(),
        selected: usize = 0,
        ;
        on_change: usize,
    }
}

component! {
    /// A line of text, with some that the user may mean.
    SuggestBox {
        text: SharedString,
        placeholder: SharedString,
        accessibility_label: SharedString,
        ;
        suggestions: Vec<SharedString> = Vec::new(),
        ;
        on_text_changed: SharedString,
        /// The place of the suggestion, if it is one, and the text.
        on_submitted: (Option<usize>, SharedString),
    }
}
