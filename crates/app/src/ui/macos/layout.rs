use gpui::{App, ElementId, IntoElement, ParentElement, RenderOnce, ScrollHandle, Styled, Window, div, prelude::*, px};
use gpui_component::scroll::ScrollableElement;
use objc2::rc::Retained;
use objc2_app_kit::{NSControl, NSSegmentedControl};
use objc2_foundation::NSString;

use super::{appkit::Native, fields::on_action};
use crate::ui::{ScrollViewer, SelectorBar};

pub type ScrollViewHandle = ScrollHandle;

pub fn scroll_handle(scroll: &ScrollViewHandle) -> ScrollHandle {
    scroll.clone()
}

impl RenderOnce for ScrollViewer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = ElementId::from((self.id.clone(), "scroll"));
        let own = window.use_keyed_state(key, cx, |_, _| ScrollHandle::new()).read(cx).clone();
        let scroll = self.scroll.unwrap_or(own);
        let view = div().id(self.id).size_full().overflow_y_scroll().track_scroll(&scroll).children(self.content);
        div().relative().size_full().child(view).vertical_scrollbar(&scroll)
    }
}

/// Without the icons, as the programs of macOS have it.
impl RenderOnce for SelectorBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let bar = Native::of(self.id, window, cx, |main| Retained::into_super(NSSegmentedControl::new(main)));
        let Some(native) = bar else { return div() };
        let bar = native.control.downcast_ref::<NSSegmentedControl>().expect("it was made as a bar");
        if bar.segmentCount() != self.parts.len() as isize {
            bar.setSegmentCount(self.parts.len() as isize);
        }
        for (index, (name, _)) in (0..).zip(&self.parts) {
            if bar.labelForSegment(index).is_none_or(|label| label.to_string() != name.as_ref()) {
                bar.setLabel_forSegment(&NSString::from_str(name), index);
            }
        }
        let wanted = self.selected_index.map_or(-1, |index| index as isize);
        if native.is_settled() && bar.selectedSegment() != wanted {
            bar.setSelectedSegment(wanted);
        }
        let on_change = self.on_selection_changed;
        let read = |control: &NSControl| {
            let bar = control.downcast_ref::<NSSegmentedControl>();
            bar.and_then(|bar| usize::try_from(bar.selectedSegment()).ok())
        };
        let tell = move |index: Option<usize>, window: &mut Window, cx: &mut App| {
            if let Some(index) = index {
                on_change(index, window, cx);
            }
        };
        on_action(&native, read, std::rc::Rc::new(tell), window, cx);
        div().w_full().flex().justify_center().pb(px(4.0)).child(native.element(None, cx))
    }
}
