//! The tabs in the title bar, as the browsers have them, over the navigation.

use std::sync::{Arc, LazyLock};

use gpui::{App, Image, ImageFormat, IntoElement, ParentElement, RenderOnce, Styled, Window, div, img, px};
use gpui_winui::{
    NavigationView, NavigationViewBackButtonVisible, NavigationViewItem, NavigationViewMenuItem, TabView, TabViewItem,
    TabViewWidthMode, TitleBar, TitleBarContentAlignment, active_theme, icons::glyphs, paint::hsla, theme::keys,
};

use crate::{
    motion::enter,
    ui::{Body, Handler, Header, Place, Screen, ScrollViewer, Shell, Sidebar, TabIcon, Tabs},
    widgets::{Colors, icon_button},
};

const TAB_WIDTH: f32 = 220.0;
/// The height of a strip of tabs, with the space above them.
const STRIP: f32 = 40.0;
const TAB_TOP: f32 = 8.0;

static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(ImageFormat::Svg, include_bytes!("../../../../../assets/icon.svg").to_vec()))
});

fn title_bar(tabs: Tabs, on_menu: Handler<()>, window: &Window, cx: &App) -> TitleBar {
    let count = tabs.items.len() as f32;
    let items = tabs.items.into_iter().map(|tab| {
        let item = TabViewItem::new(tab.id).header(tab.label).closable(tab.can_close);
        match tab.icon {
            TabIcon::Glyph(glyph) => item.icon(glyph),
            TabIcon::Picture(picture) => item.icon(picture),
        }
    });
    let (on_select, on_close) = (tabs.on_select, tabs.on_close);
    let tabs = TabView::new("tabs")
        .items(items)
        .selected_index(Some(tabs.selected))
        .width_mode(TabViewWidthMode::Equal)
        .add_tab_button_visible(false)
        .on_selection_changed(move |index, window, cx| on_select(index, window, cx))
        .on_tab_close_requested(move |index, window, cx| on_close(index, window, cx));
    // The rest of the bar moves the window.
    let room = f32::from(window.viewport_size().width) - 400.0;
    let width = (TAB_WIDTH * count + 24.0).min(room);
    // The tabs draw their own part of the line. The rest reaches the edges of the window, which cut it.
    let line = hsla(active_theme(cx).color(keys::TAB_VIEW_BORDER_BRUSH));
    let line = || div().absolute().bottom_0().h(px(1.0)).bg(line);
    let menu = icon_button("menu", glyphs::GLOBAL_NAV_BUTTON, tr!("Menu"));
    // On the same axis as the text of the tabs.
    let name = div()
        .relative()
        .flex_none()
        .h(px(STRIP))
        .pt(px(TAB_TOP))
        .pr(px(16.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(line().left(px(-100.0)).right_0())
        .child(TitleBar::interactive(menu.on_click(move |_, window, cx| on_menu((), window, cx))))
        .child(img(LOGO.clone()).size(px(16.0)).flex_none())
        .child(div().text_size(px(12.0)).child("Shellgate"));
    let content = div()
        .w_full()
        .h(px(STRIP))
        .flex()
        .child(name)
        .child(TitleBar::interactive(div().flex_none().w(px(width)).h(px(STRIP)).overflow_hidden().child(tabs)))
        .child(div().relative().flex_1().h(px(STRIP)).child(line().left_0().right(px(-400.0))));
    TitleBar::new("title-bar")
        // By default it is taller than the tabs.
        .height(STRIP)
        .window_title_bar(true)
        .content_alignment(TitleBarContentAlignment::Stretch)
        .content_is_drag_region(true)
        .content(content)
}

fn item(place: Place) -> NavigationViewMenuItem {
    NavigationViewItem::new(place.key, place.label)
        .icon(place.icon)
        .expanded(true)
        .children(place.inside.into_iter().map(item).collect::<Vec<_>>())
        .into()
}

fn navigation(sidebar: Sidebar, content: impl IntoElement) -> NavigationView {
    let (on_select, on_open_change) = (sidebar.on_select, sidebar.on_open_change);
    let pages = sidebar.pages.into_iter().map(|p| NavigationViewItem::new(p.key, p.label).icon(p.icon));
    NavigationView::new("navigation")
        .back_button_visible(NavigationViewBackButtonVisible::Collapsed)
        // It is in the title bar.
        .pane_toggle_button_visible(false)
        .open_pane_length(260.0)
        .pane_visible(sidebar.is_here)
        .pane_open(sidebar.is_open)
        .on_pane_open_change(move |open, window, cx| on_open_change(open, window, cx))
        .menu_items(sidebar.places.into_iter().map(item).collect::<Vec<_>>())
        // The one of the library cannot be translated.
        .settings_visible(false)
        .footer_menu_items(pages.collect::<Vec<_>>())
        .selected(Some(sidebar.selected))
        .on_selection_changed(move |event, window, cx| on_select(event.selected_key.clone(), window, cx))
        .content(content)
}

fn header(header: Header, colors: Colors) -> gpui::Div {
    let actions = div().flex().items_center().gap(px(8.0)).children(header.actions);
    let Some(detail) = header.detail else {
        let back = header.on_back.map(|(label, on_back)| {
            icon_button("back", glyphs::BACK, label).on_click(move |_, window, cx| on_back((), window, cx))
        });
        let title = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .text_size(px(28.0))
            .children(back)
            .children(header.picture.map(|p| p(32.0)))
            .child(header.title)
            .children(header.badges);
        return div().flex().items_center().justify_between().pb(px(8.0)).child(title).child(actions);
    };
    let title = div()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .child(div().truncate().text_size(px(20.0)).line_height(px(28.0)).child(header.title))
        .child(div().truncate().text_size(px(12.0)).text_color(colors.secondary).child(detail));
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(24.0))
        .pt(px(20.0))
        .pb(px(8.0))
        .children(header.picture.map(|p| p(44.0)))
        .child(title)
        .children(header.badges)
        .child(div().flex_1())
        .child(actions)
}

fn page(screen: Screen, colors: Colors) -> impl IntoElement {
    let above = screen.header.map(|h| header(h, colors));
    let page = match screen.body {
        // The title scrolls with the page.
        Body::Document { id, content, scroll, max_width } => {
            let page = div().w_full().flex().flex_col().gap(px(8.0)).p(px(24.0));
            let page = max_width.into_iter().fold(page, |page, width| page.max_w(px(width)));
            let view = ScrollViewer::new(id).scroll(scroll);
            view.child(page.children(above).children(screen.search).children(screen.scopes).child(content))
                .into_any_element()
        }
        Body::Whole(content) => {
            let content = div().flex_1().min_h(px(0.0)).child(content);
            div().size_full().flex().flex_col().children(above).child(content).into_any_element()
        }
    };
    enter(screen.id, page)
}

impl RenderOnce for Shell {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Colors::of(cx);
        let bar = title_bar(self.tabs, self.sidebar.on_button.clone(), window, cx);
        let main = div().relative().flex_1().min_w(px(0.0)).h_full().overflow_hidden();
        let main = main.child(page(self.screen, colors)).children(self.floating);
        let content = div().size_full().flex().child(main).children(self.side);
        // The menu of the library is taller than its space, and touches the edge.
        let below = div().flex_1().min_h(px(0.0)).pb(px(4.0)).child(navigation(self.sidebar, content));
        div().size_full().flex().flex_col().child(bar).child(below)
    }
}
