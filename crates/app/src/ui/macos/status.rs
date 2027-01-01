use gpui::{App, IntoElement, ParentElement, RenderOnce, Styled, Window, div, prelude::*, px};
use gpui_component::{
    Sizable, Size,
    alert::{Alert, AlertVariant},
    progress::Progress,
    spinner::Spinner,
    tooltip::Tooltip,
};

use crate::ui::{Button, InfoBar, InfoBarSeverity, ProgressBar, ProgressRing, ToolTip};

impl RenderOnce for InfoBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let variant = match self.severity {
            InfoBarSeverity::Informational => AlertVariant::Info,
            InfoBarSeverity::Warning => AlertVariant::Warning,
            InfoBarSeverity::Error => AlertVariant::Error,
        };
        let bar = Alert::new(self.id, self.message)
            .with_variant(variant)
            .when(!self.title.is_empty(), |bar| bar.title(self.title))
            .when_some(self.close, |bar, close| bar.on_close(move |_, window, cx| close(window, cx)));
        // The library has no place for a button.
        let action = self.act.map(|(label, act)| {
            let button = Button::new("info-action").content(label).on_click(move |_, window, cx| act(window, cx));
            div().flex().child(button)
        });
        div().w_full().flex().flex_col().gap(px(8.0)).child(bar).children(action)
    }
}

impl RenderOnce for ProgressRing {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().id(self.id).flex_none().child(Spinner::new().with_size(Size::Size(px(self.size))))
    }
}

impl RenderOnce for ProgressBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        Progress::new(self.id)
            .value(self.value.unwrap_or_default() as f32)
            .loading(self.value.is_none())
            .accessibility_label(self.accessibility_label)
    }
}

impl RenderOnce for ToolTip {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // The system puts it always at the pointer, and below it.
        let text = self.text;
        div()
            .id(self.id)
            .flex_none()
            .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
            .child(self.child)
    }
}
