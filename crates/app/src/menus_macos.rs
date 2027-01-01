//! The menus on macOS: those of the system, through `gpui-component`.

use std::{cell::Cell, rc::Rc};

use gpui::{
    Action, AnyElement, AnyWindowHandle, App, Bounds, ElementId, Global, IntoElement, Pixels, Point, SharedString,
    Window, div, point, prelude::*, px,
};
use gpui_component::native_menu::NativeMenu;
use gpui_winui::{FlyoutPlacementMode, icons::Glyph};

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// An entry of the last menu that was opened: the library tells the choice with an action.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = shellgate, no_json)]
struct Choose(usize);

/// What the entries of the last menu do, and its window.
struct Opened(AnyWindowHandle, Vec<Run>);

impl Global for Opened {}

pub fn init(cx: &mut App) {
    cx.on_action(|Choose(index), cx| {
        let Some(Opened(window, runs)) = cx.try_global::<Opened>() else { return };
        let (window, run) = (*window, runs.get(*index).cloned());
        // The window is borrowed while it tells the action.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| run.inspect(|run| run(window, cx)));
        });
    });
}

pub enum MenuFlyoutItemBase {
    Entry { label: SharedString, disabled: bool, checked: Option<bool>, run: Option<Run> },
    Inside(SharedString, Vec<MenuFlyoutItemBase>),
    Separator,
}

pub struct MenuFlyoutItem {
    label: SharedString,
    disabled: bool,
    run: Option<Run>,
}

impl MenuFlyoutItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), disabled: false, run: None }
    }

    /// The library cannot draw SF Symbols in a menu of the system.
    pub fn icon(self, _: Glyph) -> Self {
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.run = Some(Rc::new(run));
        self
    }
}

impl From<MenuFlyoutItem> for MenuFlyoutItemBase {
    fn from(MenuFlyoutItem { label, disabled, run }: MenuFlyoutItem) -> Self {
        Self::Entry { label, disabled, checked: None, run }
    }
}

pub struct ToggleMenuFlyoutItem {
    item: MenuFlyoutItem,
    checked: bool,
}

impl ToggleMenuFlyoutItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { item: MenuFlyoutItem::new(label), checked: false }
    }

    /// As for the other entries.
    pub fn icon(self, _: Glyph) -> Self {
        self
    }

    /// Before `on_change`, which tells the opposite.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn on_change(mut self, run: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        let checked = self.checked;
        self.item = self.item.on_click(move |window, cx| run(!checked, window, cx));
        self
    }
}

impl From<ToggleMenuFlyoutItem> for MenuFlyoutItemBase {
    fn from(ToggleMenuFlyoutItem { item, checked }: ToggleMenuFlyoutItem) -> Self {
        let MenuFlyoutItem { label, disabled, run } = item;
        Self::Entry { label, disabled, checked: Some(checked), run }
    }
}

pub struct MenuFlyoutSubItem {
    label: SharedString,
    items: Vec<MenuFlyoutItemBase>,
}

impl MenuFlyoutSubItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), items: Vec::new() }
    }

    /// As for the other entries.
    pub fn icon(self, _: Glyph) -> Self {
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = MenuFlyoutItemBase>) -> Self {
        self.items = items.into_iter().collect();
        self
    }
}

impl From<MenuFlyoutSubItem> for MenuFlyoutItemBase {
    fn from(item: MenuFlyoutSubItem) -> Self {
        Self::Inside(item.label, item.items)
    }
}

pub struct MenuFlyoutSeparator;

impl From<MenuFlyoutSeparator> for MenuFlyoutItemBase {
    fn from(_: MenuFlyoutSeparator) -> Self {
        Self::Separator
    }
}

fn native(items: Vec<MenuFlyoutItemBase>, runs: &mut Vec<Run>) -> NativeMenu {
    items.into_iter().fold(NativeMenu::new(), |menu, item| match item {
        MenuFlyoutItemBase::Separator => menu.separator(),
        MenuFlyoutItemBase::Inside(label, items) => menu.submenu(label, native(items, runs)),
        MenuFlyoutItemBase::Entry { label, disabled, checked, run } => {
            let action = Box::new(Choose(runs.len()));
            runs.push(run.unwrap_or_else(|| Rc::new(|_, _| {})));
            match checked {
                Some(checked) => menu.menu_with_check(label, checked, action),
                None => menu.menu_with_disabled(label, disabled, action),
            }
        }
    })
}

#[derive(Default)]
struct Place {
    bounds: Cell<Option<Bounds<Pixels>>>,
    /// Where to open the menu, once its entries are up to date.
    wanted: Cell<Option<Point<Pixels>>>,
}

#[derive(Clone)]
pub struct FlyoutHandle(Rc<Place>);

impl FlyoutHandle {
    pub fn show(&self, window: &mut Window, cx: &mut App) {
        // Below what opens it.
        let at = self.0.bounds.get().map(|b| b.bottom_left() + point(px(0.0), px(4.0)));
        self.show_at(at.unwrap_or_default(), window, cx);
    }

    pub fn show_at(&self, at: Point<Pixels>, window: &mut Window, _: &mut App) {
        self.0.wanted.set(Some(at));
        window.refresh();
    }

    pub fn target_bounds(&self, _: &App) -> Option<Bounds<Pixels>> {
        self.0.bounds.get()
    }
}

type Target = Box<dyn FnOnce(&FlyoutHandle, &mut Window, &mut App) -> AnyElement>;

#[derive(IntoElement)]
pub struct MenuFlyout {
    id: ElementId,
    items: Vec<MenuFlyoutItemBase>,
    target: Option<Target>,
}

impl MenuFlyout {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into(), items: Vec::new(), target: None }
    }

    pub fn items(mut self, items: impl IntoIterator<Item = MenuFlyoutItemBase>) -> Self {
        self.items = items.into_iter().collect();
        self
    }

    /// The system finds the place where the menu fits.
    pub fn placement(self, _: FlyoutPlacementMode) -> Self {
        self
    }

    pub fn target<E: IntoElement>(
        mut self,
        target: impl FnOnce(&FlyoutHandle, &mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.target = Some(Box::new(move |handle, window, cx| target(handle, window, cx).into_any_element()));
        self
    }
}

impl RenderOnce for MenuFlyout {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let place = window.use_keyed_state(self.id, cx, |_, _| Rc::new(Place::default())).read(cx).clone();
        if let Some(at) = place.wanted.take() {
            let mut runs = Vec::new();
            let menu = native(self.items, &mut runs);
            window.defer(cx, move |window, cx| {
                cx.set_global(Opened(window.window_handle(), runs));
                menu.show(at, window, cx);
            });
        }
        let target = self.target.map(|target| target(&FlyoutHandle(place.clone()), window, cx));
        div().on_children_prepainted(move |bounds, _, _| place.bounds.set(bounds.first().copied())).children(target)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Render, TestAppContext};

    use super::*;

    struct Page(Vec<bool>);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let page = cx.entity();
            let choice = ToggleMenuFlyoutItem::new("Choice")
                .checked(true)
                .on_change(move |on, _, cx| page.update(cx, |page, _| page.0.push(on)));
            let inside = MenuFlyoutSubItem::new("Inside").items([choice.into()]);
            MenuFlyout::new("menu")
                .items([MenuFlyoutItem::new("First").into(), MenuFlyoutSeparator.into(), inside.into()])
                .target(|handle, _, _| {
                    let handle = handle.clone();
                    div().id("open").size(px(20.0)).on_click(move |_, window, cx| handle.show(window, cx))
                })
        }
    }

    #[gpui::test]
    fn a_choice_reaches_its_entry(cx: &mut TestAppContext) {
        cx.update(crate::ui::init);
        let (page, cx) = cx.add_window_view(|_, _| Page(Vec::new()));
        cx.simulate_click(point(px(5.0), px(5.0)), Default::default());
        // What the library tells when the system closes the menu.
        cx.dispatch_action(Choose(1));
        page.read_with(cx, |page, _| assert_eq!(page.0, [false]));
    }
}
