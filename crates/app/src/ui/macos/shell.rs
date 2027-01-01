//! The sidebar on the glass of the system, as tall as the window, and the bar of the page beside it.

use std::ptr::NonNull;

use gpui::{
    App, IntoElement, NativeView, ParentElement, Pixels, Point, RenderOnce, Styled, Window, div, point, prelude::*, px,
};
use gpui_component::{
    TitleBar,
    sidebar::{Sidebar as Side, SidebarItem, SidebarMenu, SidebarMenuItem},
    tab::{Tab, TabBar},
};
use gpui_winui::{active_theme, icons::glyphs, paint::hsla, theme::keys};
use objc2::{MainThreadMarker, MainThreadOnly, runtime::AnyClass};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSGlassEffectView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectView,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::symbols::symbol;
use crate::{
    motion::enter,
    ui::{
        Body, Button, FontIcon, Handler, Header, Place, ScrollViewer, SearchBox, Shell, Sidebar, TEXT, TabIcon, Tabs,
        ToolTipExt,
    },
    widgets::{Colors, icon_button},
};

/// The height of the bar, with the buttons of the window in the middle of it.
const BAR: f32 = 52.0;
pub const LIGHTS: Point<Pixels> = point(px(20.0), px(19.0));
/// What the buttons of the window take.
const LIGHTS_WIDTH: f32 = 84.0;
const WIDTH: f32 = 260.0;
const SEARCH: f32 = 220.0;
/// Between the glass and the edges of the window.
const INSET: f32 = 8.0;
const RADIUS: f32 = 18.0;
/// With `GAP` it makes the 32 points of a line of medium size in the sidebars of macOS.
const LINE: f32 = 28.0;
/// As the library has, more or less, between the lines inside another.
const GAP: f32 = 4.0;
const ICON: f32 = 17.0;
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

fn entry(place: Place, selected: &str, on_select: &Handler<gpui::SharedString>) -> SidebarMenuItem {
    let (choose, key) = (on_select.clone(), place.key.clone());
    let line = SidebarMenuItem::new(place.label)
        .id(place.key.clone())
        .active(place.key == selected)
        .default_open(true)
        .min_h(px(LINE))
        .text_size(TEXT)
        .on_click(move |_, window, cx| choose(key.clone(), window, cx));
    let line = symbol(place.icon).into_iter().fold(line, |line, icon| line.icon(icon.size(px(ICON))));
    line.children(place.inside.into_iter().map(|p| entry(p, selected, on_select)))
}

fn sidebar(sidebar: Sidebar, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let glass = window.use_keyed_state("sidebar-glass", cx, |window, cx| glass(window, cx)).read(cx).clone();
    let (selected, on_select) = (sidebar.selected, sidebar.on_select);
    let menu = |places: Vec<Place>| {
        SidebarMenu::new().gap(px(GAP)).children(places.into_iter().map(|p| entry(p, &selected, &on_select)))
    };
    // The material reaches the edges: around the glass the background of the window covers it.
    let back = hsla(active_theme(cx).color(keys::SOLID_BACKGROUND_FILL_COLOR_BASE_BRUSH));
    let margin = div()
        .absolute()
        .inset(px(-OUTSIDE))
        .border(px(OUTSIDE + INSET))
        .rounded(px(OUTSIDE + INSET + RADIUS))
        .border_color(back);
    let pages = div().w_full().child(SidebarItem::render(menu(sidebar.pages), "pages", window, cx));
    let places = Side::new("sidebar")
        .collapsible(false)
        .w(px(WIDTH - 2.0 * INSET))
        .h_full()
        .border_0()
        .bg(gpui::transparent_black())
        .text_color(Colors::of(cx).primary)
        // The bar goes there.
        .header(div().h(px(BAR - INSET - 8.0)))
        .child(menu(sidebar.places))
        .footer(pages);
    let above = div().absolute().inset_0().p(px(INSET)).occlude().child(places);
    let pane = div().relative().flex_none().w(px(WIDTH)).h_full().overflow_hidden();
    let button = div().w_full().flex().justify_end().pr(px(INSET + 8.0)).child(menu_button(sidebar.on_button));
    let bar = div().absolute().top_0().left_0().w_full().child(bar(0.0).child(button));
    pane.children(glass).child(margin).child(above).child(bar)
}

/// It moves the window.
fn bar(left: f32) -> TitleBar {
    TitleBar::new().h(px(BAR)).border_0().bg(gpui::transparent_black()).pl(px(left)).pr(px(0.0))
}

fn menu_button(on_menu: Handler<()>) -> impl IntoElement {
    icon_button("menu", glyphs::GLOBAL_NAV_BUTTON, tr!("Menu")).on_click(move |_, window, cx| on_menu((), window, cx))
}

/// What the page is about, and its buttons: on macOS they do not scroll.
fn header(header: Header, search: Option<SearchBox>, colors: Colors) -> gpui::Div {
    let back = header.on_back.map(|(label, on_back)| {
        icon_button("back", glyphs::BACK, label).on_click(move |_, window, cx| on_back((), window, cx))
    });
    let detail = header.detail.map(|detail| {
        div().truncate().text_size(px(11.0)).line_height(px(14.0)).text_color(colors.secondary).child(detail)
    });
    let title = div().truncate().text_size(px(15.0)).line_height(px(18.0)).font_weight(gpui::FontWeight::SEMIBOLD);
    let title = div().min_w(px(60.0)).flex().flex_col().child(title.child(header.title)).children(detail);
    let line = div().flex_1().min_w(px(0.0)).h_full().flex().items_center().gap(px(10.0));
    line.children(back)
        .children(header.picture.map(|p| p(26.0)))
        .child(title)
        .children(header.badges)
        .child(div().flex_1())
        .child(div().flex_none().flex().items_center().gap(px(6.0)).children(header.actions))
        .children(search.map(|s| div().flex_1().max_w(px(SEARCH)).child(s.placeholder(tr!("Search")))))
}

/// Below the bar, as in Finder, and only when there is something to choose.
fn strip(tabs: Tabs) -> Option<impl IntoElement> {
    if tabs.items.len() < 2 {
        return None;
    }
    let (on_select, on_close) = (tabs.on_select, tabs.on_close);
    let items = tabs.items.into_iter().enumerate().map(|(index, tab)| {
        let icon = match tab.icon {
            TabIcon::Glyph(glyph) => FontIcon::new(glyph).font_size(14.0).into_any_element(),
            TabIcon::Picture(picture) => picture,
        };
        let on_close = on_close.clone();
        let close = tab.can_close.then(|| {
            let label = tr!("Close %{name}", name = tab.label);
            let icon = FontIcon::new(glyphs::CANCEL).font_size(9.0).into_any_element();
            let close = Button::new("close").subtle().accessibility_label(label.clone()).content(icon);
            let close = close.on_click(move |_, window, cx| {
                // Or it would also choose the tab.
                cx.stop_propagation();
                on_close(index, window, cx);
            });
            close.tool_tip(("close", 1usize), label).below()
        });
        let close = close.map(|close| div().id(tab.id).child(close));
        Tab::new().label(tab.label).flex_1().prefix(div().pl(px(8.0)).child(icon)).suffix(div().children(close))
    });
    let bar = TabBar::new("tabs").segmented().w_full().selected_index(tabs.selected).children(items);
    let bar = bar.on_click(move |index, window, cx| on_select(*index, window, cx));
    Some(div().flex_none().px(px(20.0)).pb(px(8.0)).child(bar))
}

impl RenderOnce for Shell {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Colors::of(cx);
        let has_sidebar = self.sidebar.is_here && self.sidebar.is_open;
        let on_menu = self.sidebar.on_button.clone();
        let side = has_sidebar.then(|| sidebar(self.sidebar, window, cx).into_any_element());
        let above = bar(if has_sidebar { 20.0 } else { LIGHTS_WIDTH }).pr(px(16.0)).flex_none().gap(px(8.0));
        let above = above
            .children((!has_sidebar).then(|| menu_button(on_menu)))
            .children(self.screen.header.map(|h| header(h, self.screen.search, colors)));
        let body = match self.screen.body {
            Body::Document { id, content, scroll, max_width } => {
                let page = div().w_full().px(px(20.0)).pt(px(4.0)).pb(px(20.0));
                let page = max_width.into_iter().fold(page, |page, width| page.max_w(px(width)));
                let view = ScrollViewer::new(id).scroll(scroll);
                view.child(page.child(content)).into_any_element()
            }
            Body::Whole(content) => content,
        };
        let body = div().flex_1().min_h(px(0.0)).relative().overflow_hidden().child(enter(self.screen.id, body));
        let main = div().relative().flex_1().min_w(px(0.0)).h_full().flex().flex_col();
        let main = main
            .child(above)
            .children(strip(self.tabs))
            .children(self.screen.scopes)
            .child(body)
            .children(self.floating);
        div().size_full().flex().children(side).child(main).children(self.side)
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui::{Context, KeyUpEvent, Keystroke, Modifiers, Render, SharedString, TestAppContext};

    use super::*;
    use crate::ui::Screen;

    struct Page {
        place: SharedString,
        tab: usize,
        closed: Vec<usize>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let place =
                |key: &'static str, inside| Place { key: key.into(), label: key.into(), icon: glyphs::FOLDER, inside };
            let tab = |id: &'static str| crate::ui::Tab {
                id: id.into(),
                label: id.into(),
                icon: TabIcon::Glyph(glyphs::HOME),
                can_close: id != "home",
            };
            let (page, select, close) = (cx.entity(), cx.entity(), cx.entity());
            Shell {
                sidebar: Sidebar {
                    places: vec![place("folder", vec![place("inside", Vec::new())]), place("last", Vec::new())],
                    pages: Vec::new(),
                    selected: self.place.clone(),
                    on_select: Rc::new(move |key, _, cx| {
                        page.update(cx, |page, cx| {
                            page.place = key;
                            cx.notify();
                        })
                    }),
                    is_here: true,
                    is_open: true,
                    on_button: Rc::new(|_, _, _| {}),
                    on_open_change: Rc::new(|_, _, _| {}),
                },
                tabs: Tabs {
                    items: vec![tab("home"), tab("one")],
                    selected: self.tab,
                    on_select: Rc::new(move |tab, _, cx| {
                        select.update(cx, |page, cx| {
                            page.tab = tab;
                            cx.notify();
                        })
                    }),
                    on_close: Rc::new(move |tab, _, cx| close.update(cx, |page, _| page.closed.push(tab))),
                },
                screen: Screen {
                    id: "page".into(),
                    header: None,
                    search: None,
                    scopes: None,
                    body: Body::Whole(div().into_any_element()),
                },
                floating: None,
                side: None,
            }
        }
    }

    #[gpui::test]
    fn the_sidebar_follows_mouse_and_keyboard(cx: &mut TestAppContext) {
        cx.update(crate::ui::init);
        let (page, cx) = cx.add_window_view(|_, _| Page { place: "last".into(), tab: 0, closed: Vec::new() });
        cx.simulate_click(point(px(60.0), px(84.0)), Modifiers::default());
        page.read_with(cx, |page, _| assert_eq!(page.place, "folder"));
        for (keys, place) in [("down enter", "inside"), ("down enter", "last"), ("up up enter", "folder")] {
            cx.simulate_keystrokes(keys);
            // A key may click when it is released.
            cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse("enter").unwrap() });
            page.read_with(cx, |page, _| assert_eq!(page.place, place));
        }
    }

    #[gpui::test]
    fn a_tab_is_chosen_or_closed(cx: &mut TestAppContext) {
        cx.update(crate::ui::init);
        let (page, cx) = cx.add_window_view(|_, _| Page { place: "last".into(), tab: 0, closed: Vec::new() });
        let width = cx.update(|window, _| window.viewport_size().width);
        let y = px(BAR + 14.0);
        // The button that closes is at the end of the last tab.
        cx.simulate_click(point(width - px(40.0), y), Modifiers::default());
        page.read_with(cx, |page, _| assert_eq!((page.tab, page.closed.as_slice()), (0, &[1][..])));
        cx.simulate_click(point(width - px(200.0), y), Modifiers::default());
        page.read_with(cx, |page, _| assert_eq!((page.tab, page.closed.len()), (1, 1)));
    }
}
