//! What the user presses.

use std::rc::Rc;

use gpui::{AnyElement, App, ClickEvent, Edges, ElementId, IntoElement, SharedString, Window};

use super::{Handler, MenuFlyout, component};

/// What a button shows.
pub enum Content {
    Text(SharedString),
    Element(AnyElement),
}

impl Default for Content {
    fn default() -> Self {
        Self::Text(SharedString::default())
    }
}

impl From<&'static str> for Content {
    fn from(text: &'static str) -> Self {
        Self::Text(text.into())
    }
}

impl From<SharedString> for Content {
    fn from(text: SharedString) -> Self {
        Self::Text(text)
    }
}

impl From<AnyElement> for Content {
    fn from(element: AnyElement) -> Self {
        Self::Element(element)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Plain,
    Accent,
    /// Without a background, until the mouse is on it.
    Subtle,
}

type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

component! {
    Button {
        content: Content,
        accessibility_label: SharedString,
        padding: Option<Edges<f32>>,
        ;
        look: Look = Look::Plain,
        disabled: bool = false,
        stretch: bool = false,
        tab_stop: bool = true,
        click: Option<Click> = None,
        ;
    }
}

impl Button {
    pub fn accent(self) -> Self {
        self.look(Look::Accent)
    }

    pub fn subtle(self) -> Self {
        self.look(Look::Subtle)
    }

    pub fn on_click(self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click(Some(Rc::new(handler)))
    }
}

component! {
    /// A button that stays down.
    ToggleButton {
        content: Content,
        accessibility_label: SharedString,
        ;
        checked: bool = false,
        ;
        on_change: bool,
    }
}

component! {
    /// A button that opens a menu.
    DropDownButton {
        content: Content,
        accessibility_label: SharedString,
        flyout: Option<MenuFlyout>,
        ;
        disabled: bool = false,
        ;
    }
}

component! {
    /// A button, and another one beside it that opens a menu.
    SplitButton {
        content: Content,
        accessibility_label: SharedString,
        flyout: Option<MenuFlyout>,
        ;
        accent: bool = false,
        disabled: bool = false,
        ;
        on_click: (),
    }
}

component! {
    /// A name that opens a page in the browser, in line with the text around it.
    HyperlinkButton {
        text: SharedString,
        address: SharedString,
        ;
        ;
    }
}
