//! What tells the user how things are.

use std::rc::Rc;

use gpui::{AnyElement, App, ElementId, IntoElement, SharedString, Window};

use super::component;

#[derive(Clone, Copy)]
pub enum InfoBarSeverity {
    Informational,
    Warning,
    Error,
}

pub type Act = Rc<dyn Fn(&mut Window, &mut App)>;

component! {
    /// Something to know about the page. The user can close it only if `on_close` is set.
    InfoBar {
        title: SharedString,
        message: SharedString,
        ;
        severity: InfoBarSeverity = InfoBarSeverity::Informational,
        act: Option<(SharedString, Act)> = None,
        close: Option<Act> = None,
        ;
    }
}

impl InfoBar {
    /// A button, with its label.
    pub fn action(self, label: SharedString, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.act(Some((label, Rc::new(handler))))
    }

    pub fn on_close(self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.close(Some(Rc::new(handler)))
    }
}

component! {
    /// Something is going on, it is not known for how long.
    ProgressRing {
        ;
        size: f32 = 16.0,
        ;
    }
}

component! {
    /// How much is done, out of 100; `None` if it is not known.
    ProgressBar {
        accessibility_label: SharedString,
        ;
        value: Option<f64> = None,
        ;
    }
}

/// What a control is for, when the mouse stays on it.
#[derive(IntoElement)]
pub struct ToolTip {
    pub(super) id: ElementId,
    pub(super) text: SharedString,
    pub(super) child: AnyElement,
    pub(super) below: bool,
}

impl ToolTip {
    /// Below an icon and not at the pointer, where it would cover it.
    pub fn below(mut self) -> Self {
        self.below = true;
        self
    }
}

pub trait ToolTipExt: IntoElement + Sized {
    fn tool_tip(self, id: impl Into<ElementId>, text: SharedString) -> ToolTip {
        ToolTip { id: id.into(), text, child: self.into_any_element(), below: false }
    }
}

impl<E: IntoElement> ToolTipExt for E {}
