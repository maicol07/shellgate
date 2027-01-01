//! What holds the parts of a page.

use gpui::{AnyElement, IntoElement, SharedString};

use super::{Handler, ScrollViewHandle, component, icons::Glyph};

component! {
    /// Takes the whole space, and scrolls what does not fit.
    ScrollViewer {
        scroll: Option<ScrollViewHandle>,
        content: Option<AnyElement>,
        ;
        ;
    }
}

impl ScrollViewer {
    pub fn child(self, child: impl IntoElement) -> Self {
        self.content(child.into_any_element())
    }
}

component! {
    /// The parts of a page, shown one at a time.
    SelectorBar {
        selected_index: Option<usize>,
        ;
        parts: Vec<(SharedString, Glyph)> = Vec::new(),
        ;
        on_selection_changed: usize,
    }
}
