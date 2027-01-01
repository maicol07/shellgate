use gpui::{App, Bounds, IntoElement, Point, RenderOnce, Styled, Window, prelude::*, px, size};
use gpui_winui::{self as win, ToolTipExt};

use super::with;
use crate::ui::{InfoBar, InfoBarSeverity, ProgressBar, ProgressRing, ToolTip};

impl RenderOnce for InfoBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let severity = match self.severity {
            InfoBarSeverity::Informational => win::InfoBarSeverity::Informational,
            InfoBarSeverity::Warning => win::InfoBarSeverity::Warning,
            InfoBarSeverity::Error => win::InfoBarSeverity::Error,
        };
        let bar = win::InfoBar::new(self.id)
            .severity(severity)
            .message(self.message)
            .closable(self.close.is_some())
            .open(true)
            .when_some(self.act, |bar, (label, act)| {
                bar.action(win::InfoBarAction::button(label, move |window, cx| act(window, cx)))
            })
            .when_some(self.close, |bar, close| bar.on_close(move |window, cx| close(window, cx)));
        with(bar, self.title, |bar, title| bar.title(title))
    }
}

impl RenderOnce for ProgressRing {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        win::ProgressRing::new(self.id).size(px(self.size))
    }
}

impl RenderOnce for ProgressBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        win::ProgressBar::new(self.id)
            .range(0.0, 100.0)
            .value(self.value.unwrap_or_default())
            .indeterminate(self.value.is_none())
            .accessibility_label(self.accessibility_label)
    }
}

impl RenderOnce for ToolTip {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let tip = win::ToolTip::new(self.text);
        let tip = if self.below {
            let button = Bounds::new(Point::default(), size(px(40.0), px(36.0)));
            tip.placement(win::ToolTipPlacement::Bottom).placement_rect(button)
        } else {
            tip
        };
        self.child.tool_tip(self.id, tip)
    }
}
