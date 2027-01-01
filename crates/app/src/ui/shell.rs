//! What the window shows, whatever the system: each one puts it where its programs have it.

use std::rc::Rc;

use gpui::{AnyElement, App, SharedString, Window};

use super::{Scopes, ScrollViewHandle, SearchBox, icons::Glyph};

/// What to do with a choice of the user.
pub type Handler<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// A line of the sidebar.
pub struct Place {
    pub key: SharedString,
    pub label: SharedString,
    pub icon: Glyph,
    pub inside: Vec<Place>,
}

pub struct Sidebar {
    pub places: Vec<Place>,
    /// Apart from the others, at the bottom.
    pub pages: Vec<Place>,
    pub selected: SharedString,
    pub on_select: Handler<SharedString>,
    /// Whether this page has one.
    pub is_here: bool,
    pub is_open: bool,
    /// The button that opens and closes it.
    pub on_button: Handler<()>,
    /// It may close by itself, but not on macOS.
    #[allow(dead_code)]
    pub on_open_change: Handler<bool>,
}

pub enum TabIcon {
    Glyph(Glyph),
    Picture(AnyElement),
}

pub struct Tab {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: TabIcon,
    pub can_close: bool,
}

pub struct Tabs {
    pub items: Vec<Tab>,
    pub selected: usize,
    pub on_select: Handler<usize>,
    pub on_close: Handler<usize>,
}

/// Draws an image as large as asked.
pub type Picture = Box<dyn FnOnce(f32) -> AnyElement>;

/// What a page is about, and what can be done with it.
#[derive(Default)]
pub struct Header {
    /// Where the page was opened from.
    pub on_back: Option<(SharedString, Handler<()>)>,
    pub picture: Option<Picture>,
    pub title: SharedString,
    /// Only the page of a system has it.
    pub detail: Option<SharedString>,
    pub badges: Vec<AnyElement>,
    pub actions: Vec<AnyElement>,
}

pub enum Body {
    /// It scrolls, with a margin.
    Document { id: &'static str, content: AnyElement, scroll: Option<ScrollViewHandle>, max_width: Option<f32> },
    /// It takes all the space.
    Whole(AnyElement),
}

/// The page that is shown.
pub struct Screen {
    /// Another one comes in with a movement.
    pub id: SharedString,
    pub header: Option<Header>,
    /// What a document is searched with, and what it shows of a kind.
    pub search: Option<SearchBox>,
    pub scopes: Option<Scopes>,
    pub body: Body,
}

/// The content of a window.
#[derive(gpui::IntoElement)]
pub struct Shell {
    pub sidebar: Sidebar,
    pub tabs: Tabs,
    pub screen: Screen,
    /// Over the bottom of the page.
    pub floating: Option<AnyElement>,
    /// The details of what is selected, with their present width.
    pub side: Option<AnyElement>,
}
