//! The sidebar on macOS: the one of `gpui-component`, on the glass of the system.

use std::{ptr::NonNull, rc::Rc};

use gpui::{
    AnyElement, App, IntoElement, NativeView, ParentElement, SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_component::{
    ActiveTheme,
    sidebar::{Sidebar, SidebarItem, SidebarMenu, SidebarMenuItem},
};
use gpui_winui::{NavigationViewBackButtonVisible, active_theme, icons::Glyph, paint::hsla, theme::keys};
use objc2::{MainThreadMarker, MainThreadOnly, runtime::AnyClass};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSGlassEffectView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::{icons_macos::symbol, ui_macos::title_bar};

/// Between the glass and the edges of the window.
const INSET: f32 = 8.0;
const RADIUS: f32 = 18.0;
/// More than the radius: the outer corners of the margin are out of sight.
const OUTSIDE: f32 = 40.0;

/// The material of a sidebar, with a pane of glass on it from macOS 26.
fn glass(window: &mut Window, cx: &mut App) -> Option<NativeView> {
    let main = MainThreadMarker::new()?;
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 300.0));
    let fills = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;
    let back = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(main), frame);
    back.setMaterial(NSVisualEffectMaterial::Sidebar);
    back.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    if AnyClass::get(c"NSGlassEffectView").is_some() {
        let inset = f64::from(INSET);
        let inside = NSRect::new(NSPoint::new(inset, inset), NSSize::new(300.0 - 2.0 * inset, 300.0 - 2.0 * inset));
        let pane = NSGlassEffectView::initWithFrame(NSGlassEffectView::alloc(main), inside);
        pane.setCornerRadius(RADIUS.into());
        pane.setAutoresizingMask(fills);
        back.addSubview(&pane);
    }
    // SAFETY: it is a live `NSView` without a superview, which GPUI retains.
    unsafe { NativeView::new(NonNull::from(&*back).cast(), window, cx) }.ok()
}

pub struct NavigationViewItem {
    key: SharedString,
    label: SharedString,
    icon: Option<Glyph>,
    expanded: bool,
    children: Vec<NavigationViewItem>,
}

/// What a menu is made of: here, only items.
pub struct NavigationViewMenuItem(NavigationViewItem);

impl From<NavigationViewItem> for NavigationViewMenuItem {
    fn from(item: NavigationViewItem) -> Self {
        Self(item)
    }
}

impl NavigationViewItem {
    pub fn new(key: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { key: key.into(), label: label.into(), icon: None, expanded: false, children: Vec::new() }
    }

    pub fn icon(mut self, glyph: Glyph) -> Self {
        self.icon = Some(glyph);
        self
    }

    /// How it starts.
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = NavigationViewMenuItem>) -> Self {
        self.children = children.into_iter().map(|i| i.0).collect();
        self
    }

    fn entry(self, selected: Option<&SharedString>, on_selection: &Option<OnSelection>) -> SidebarMenuItem {
        let (on_selection_changed, key) = (on_selection.clone(), self.key.clone());
        let entry = SidebarMenuItem::new(self.label)
            .id(self.key.clone())
            .active(selected == Some(&self.key))
            .default_open(self.expanded)
            .on_click(move |_, window, cx| {
                if let Some(on_selection) = &on_selection_changed {
                    on_selection(&SelectionChanged { selected_key: key.clone() }, window, cx);
                }
            });
        let entry = self.icon.and_then(symbol).into_iter().fold(entry, |entry, icon| entry.icon(icon));
        entry.children(self.children.into_iter().map(|i| i.entry(selected, on_selection)))
    }
}

pub struct SelectionChanged {
    pub selected_key: SharedString,
}

type OnSelection = Rc<dyn Fn(&SelectionChanged, &mut Window, &mut App)>;

/// A sidebar as tall as the window, beside the content.
#[derive(IntoElement)]
pub struct NavigationView {
    id: &'static str,
    width: f32,
    is_shown: bool,
    is_open: bool,
    menu: Vec<NavigationViewItem>,
    footer: Vec<NavigationViewItem>,
    selected: Option<SharedString>,
    on_selection: Option<OnSelection>,
    content: Option<AnyElement>,
}

impl NavigationView {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            width: 260.0,
            is_shown: true,
            is_open: true,
            menu: Vec::new(),
            footer: Vec::new(),
            selected: None,
            on_selection: None,
            content: None,
        }
    }

    /// There is none here.
    pub fn back_button_visible(self, _: NavigationViewBackButtonVisible) -> Self {
        self
    }

    /// There is none here.
    pub fn pane_toggle_button_visible(self, _: bool) -> Self {
        self
    }

    /// There are none here.
    pub fn settings_visible(self, _: bool) -> Self {
        self
    }

    /// It never closes by itself.
    pub fn on_pane_open_change(self, _: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self
    }

    pub fn open_pane_length(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn pane_visible(mut self, visible: bool) -> Self {
        self.is_shown = visible;
        self
    }

    pub fn pane_open(mut self, open: bool) -> Self {
        self.is_open = open;
        self
    }

    pub fn menu_items(mut self, items: impl IntoIterator<Item = impl Into<NavigationViewMenuItem>>) -> Self {
        self.menu = items.into_iter().map(|i| i.into().0).collect();
        self
    }

    pub fn footer_menu_items(mut self, items: impl IntoIterator<Item = impl Into<NavigationViewMenuItem>>) -> Self {
        self.footer = items.into_iter().map(|i| i.into().0).collect();
        self
    }

    pub fn selected(mut self, key: Option<impl Into<SharedString>>) -> Self {
        self.selected = key.map(Into::into);
        self
    }

    pub fn on_selection_changed(
        mut self,
        handler: impl Fn(&SelectionChanged, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selection = Some(Rc::new(handler));
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }
}

impl RenderOnce for NavigationView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Kept while the sidebar is hidden too.
        let glass = window.use_keyed_state("sidebar-glass", cx, |window, cx| glass(window, cx)).read(cx).clone();
        let menu = |items: Vec<NavigationViewItem>| {
            let entries = items.into_iter().map(|i| i.entry(self.selected.as_ref(), &self.on_selection));
            SidebarMenu::new().children(entries)
        };
        // The material reaches the edges: around the glass the background of the window covers it.
        let back = hsla(active_theme(cx).color(keys::SOLID_BACKGROUND_FILL_COLOR_BASE_BRUSH));
        let margin = div()
            .absolute()
            .inset(px(-OUTSIDE))
            .border(px(OUTSIDE + INSET))
            .rounded(px(OUTSIDE + INSET + RADIUS))
            .border_color(back);
        let footer = div().w_full().child(SidebarItem::render(menu(self.footer), "footer", window, cx));
        let sidebar = Sidebar::new(self.id)
            .collapsible(false)
            .w(px(self.width - 2.0 * INSET))
            .h_full()
            .border_0()
            .bg(gpui::transparent_black())
            .text_color(cx.theme().foreground)
            .header(title_bar(true).w_full())
            .child(menu(self.menu))
            .footer(footer);
        let above = div().absolute().inset_0().p(px(INSET)).occlude().child(sidebar);
        let pane = div().relative().flex_none().w(px(self.width)).h_full().overflow_hidden();
        let pane = pane.children(glass).child(margin).child(above);
        div()
            .size_full()
            .flex()
            .children((self.is_shown && self.is_open).then_some(pane))
            .child(div().flex_1().min_w(px(0.0)).h_full().children(self.content))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, KeyUpEvent, Keystroke, Modifiers, Render, TestAppContext, point};

    use super::*;

    struct Page {
        selected: SharedString,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let page = cx.entity();
            let inside = NavigationViewItem::new("inside", "Inside");
            let folder = NavigationViewItem::new("folder", "Folder").expanded(true).children([inside.into()]);
            NavigationView::new("navigation")
                .menu_items([folder, NavigationViewItem::new("last", "Last")])
                .selected(Some(self.selected.clone()))
                .on_selection_changed(move |event, _, cx| {
                    page.update(cx, |page, cx| {
                        page.selected = event.selected_key.clone();
                        cx.notify();
                    })
                })
                .content(div())
        }
    }

    #[gpui::test]
    fn the_sidebar_follows_mouse_and_keyboard(cx: &mut TestAppContext) {
        cx.update(crate::ui::init);
        let (page, cx) = cx.add_window_view(|_, _| Page { selected: "last".into() });
        cx.simulate_click(point(px(60.0), px(79.0)), Modifiers::default());
        page.read_with(cx, |page, _| assert_eq!(page.selected, "folder"));
        for (keys, selected) in [("down enter", "inside"), ("down enter", "last"), ("up up enter", "folder")] {
            cx.simulate_keystrokes(keys);
            // A key may click when it is released.
            cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("enter").unwrap() });
            page.read_with(cx, |page, _| assert_eq!(page.selected, selected));
        }
    }
}
