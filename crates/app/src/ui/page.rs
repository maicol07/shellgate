//! The parts of a page that say what something is, more than how it is drawn.

use gpui::{AnyElement, Div, Hsla, IntoElement, SharedString};

use super::{component, icons::Glyph, theme::Color};

/// The measures of a list of connections, and what its lines show.
pub struct ListStyle {
    pub row: f32,
    pub header: f32,
    pub icon: f32,
    /// Above the first line of a group, and around all of them.
    pub above: f32,
    pub around: f32,
    /// From the end of the header to a button over it.
    pub edge: f32,
    /// A box to mark a line; without it there are only the keys.
    pub has_checks: bool,
    /// A bar beside the selected line.
    pub has_bar: bool,
    pub has_hover: bool,
    /// The buttons of a line are there only under the mouse, or when it is selected.
    pub hides_actions: bool,
    /// A frame around the lines without a header.
    pub has_frame: bool,
    pub selected: fn(crate::widgets::Colors) -> Hsla,
}

component! {
    /// Lines under a header, which opens and closes them. The one who uses it does the movement.
    ListGroup {
        label: SharedString,
        header: Option<AnyElement>,
        content: Option<AnyElement>,
        ;
        open: bool = true,
        ;
        on_toggle: (),
    }
}

component! {
    /// A part of the details that can be closed.
    Expander {
        header: SharedString,
        content: Option<AnyElement>,
        ;
        expanded: bool = false,
        ;
        on_expanded_change: bool,
    }
}

/// A kind of what is in a list.
pub struct Scope {
    pub label: SharedString,
    pub icon: Glyph,
    /// Not on macOS.
    #[allow(dead_code)]
    pub tint: Option<Color>,
    pub count: usize,
}

component! {
    /// Shows one kind at a time; the first is all of them.
    Scopes {
        ;
        choices: Vec<Scope> = Vec::new(),
        selected: usize = 0,
        ;
        on_change: usize,
    }
}

/// A part of the overview of a system.
#[derive(IntoElement)]
pub struct Panel {
    pub title: Option<SharedString>,
    pub content: Div,
}

/// Settings about the same thing.
#[derive(IntoElement)]
pub struct SettingsGroup {
    pub title: Option<SharedString>,
    pub cards: Vec<AnyElement>,
}

pub enum SettingsIcon {
    /// Of a setting: macOS does not show it.
    #[allow(dead_code)]
    Usual(Glyph),
    /// It tells one from the others.
    Own(AnyElement),
}

#[derive(IntoElement)]
pub struct SettingsCard {
    pub icon: SettingsIcon,
    pub title: SharedString,
    pub detail: SharedString,
    pub control: AnyElement,
}

/// A setting that has others inside.
#[derive(IntoElement)]
pub struct SettingsExpander {
    pub id: &'static str,
    /// Not on macOS.
    #[allow(dead_code)]
    pub icon: Glyph,
    pub title: SharedString,
    pub detail: SharedString,
    pub rows: Vec<Div>,
}
