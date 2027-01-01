use gpui::{App, IntoElement, ParentElement, RenderOnce, ScrollHandle, Styled, Window, prelude::*};
pub use gpui_winui::ScrollViewHandle;
use gpui_winui::{self as win, SelectorBarItem};

use crate::ui::{ScrollViewer, SelectorBar};

pub fn scroll_handle(scroll: &ScrollViewHandle) -> ScrollHandle {
    scroll.scroll_handle().clone()
}

impl RenderOnce for ScrollViewer {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        win::ScrollViewer::new(self.id)
            .when_some(self.scroll, |view, scroll| view.track_scroll(&scroll))
            .size_full()
            .children(self.content)
    }
}

impl RenderOnce for SelectorBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_selection_changed;
        win::SelectorBar::new(self.id)
            .items(self.parts.into_iter().map(|(name, icon)| SelectorBarItem::new(name).icon(icon)))
            .selected_index(self.selected_index)
            .on_selection_changed(move |index, window, cx| on_change(index, window, cx))
    }
}
