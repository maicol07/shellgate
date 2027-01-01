//! The tabs of the window: the connections, then one for each open system.

use std::sync::{Arc, LazyLock};

use crate::ui::{
    Button, FontIcon, SelectorBar, SelectorBarItem, TabView, TabViewItem, TabViewWidthMode, TitleBar, active_theme,
    icons::{Glyph, glyphs},
    paint::hsla,
    theme::keys,
};
use gpui::{
    AnyElement, Context, Div, Image, ImageFormat, IntoElement, ParentElement, SharedString, Styled, Window, div, img,
    prelude::*, px,
};
use shellgate_core::{Branch, Item, Kind, tree};

use crate::{
    branches::Group,
    dock::DOCK,
    hub::{Colors, Hub, glyph, icon_button, picture, production},
    live,
    log::LogView,
    metrics::MetricsView,
    motion::enter,
    text,
};

const TAB_WIDTH: f32 = 220.0;
/// The height of a strip of tabs, with the space above them.
const STRIP: f32 = 40.0;
const TAB_TOP: f32 = 8.0;

static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(ImageFormat::Svg, include_bytes!("../../../assets/icon.svg").to_vec()))
});

/// What a tab shows of its system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Overview,
    Files,
    /// The systems that are in it.
    Inside,
    Ports,
    Log,
}

pub struct Tab {
    pub id: String,
    pub part: Part,
    /// It keeps reading while the tab is open.
    pub log: Option<LogView>,
    /// While the overview is shown, and a little longer.
    pub metrics: Option<MetricsView>,
    /// Whether the user asked for the metrics since the tab is open.
    pub measured: bool,
}

fn inside<'a>(branches: Vec<Branch<'a>>, id: &str) -> Option<Vec<Branch<'a>>> {
    branches.into_iter().find_map(|b| if b.spot.id == id { Some(b.children) } else { inside(b.children, id) })
}

impl Hub {
    /// Shows a system in its tab, which opens if there is none.
    pub fn open_tab(&mut self, item: &Item, part: Part, cx: &mut Context<Self>) {
        if self.tabs.iter().all(|t| t.id != item.id) {
            self.tabs.push(Tab { id: item.id.clone(), part, log: None, metrics: None, measured: false });
        }
        self.enter_tab(Some(item.id.clone()), Some(part), cx);
    }

    /// `None` is the first tab. Without a part, it shows the one it was on.
    pub fn enter_tab(&mut self, id: Option<String>, part: Option<Part>, cx: &mut Context<Self>) {
        if self.tab.is_none() {
            self.at_home = self.selected.take();
        }
        self.tab.clone_from(&id);
        self.error = None;
        self.select(id.clone().or_else(|| self.at_home.clone()), cx);
        cx.notify();
        let item = self.items.iter().find(|i| Some(&i.id) == id.as_ref()).cloned();
        let (Some(item), Some(tab)) = (item, self.tabs.iter_mut().find(|t| Some(&t.id) == id.as_ref())) else {
            return self.leave_metrics(cx);
        };
        tab.part = part.unwrap_or(tab.part);
        let part = tab.part;
        match part {
            Part::Overview => self.measure_if_wanted(&item.id, cx),
            Part::Files => self.browse(&item, cx),
            Part::Log if tab.log.as_ref().is_none_or(|l| !l.is_open()) => {
                if let Some(catalog) = self.catalog.clone() {
                    tab.log = Some(LogView::open(catalog, &item, cx));
                }
            }
            _ => {}
        }
        self.leave_metrics(cx);
    }

    /// The system of the tab at `index` of the strip. The terminal is the last one.
    fn tab_at(&self, index: usize) -> Option<String> {
        let index = index.checked_sub(1)?;
        self.tabs.get(index).map_or_else(|| self.dock.is_open().then(|| DOCK.into()), |t| Some(t.id.clone()))
    }

    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let closed = self.tabs.remove(index);
        self.browser.forget(&closed.id);
        if self.tab.as_ref() == Some(&closed.id) {
            let next = index.checked_sub(1).and_then(|i| self.tabs.get(i)).map(|t| t.id.clone());
            self.enter_tab(next, None, cx);
        }
        cx.notify();
    }

    /// Closes the tabs of the systems that are no longer there.
    pub fn keep_tabs(&mut self, cx: &mut Context<Self>) {
        let gone = |hub: &Self| hub.tabs.iter().position(|t| hub.items.iter().all(|i| i.id != t.id));
        while let Some(index) = gone(self) {
            self.close_tab(index, cx);
        }
    }

    pub fn log_of(&mut self, id: &str) -> Option<&mut LogView> {
        self.tabs.iter_mut().find(|t| t.id == id)?.log.as_mut()
    }

    /// In a tab there is no menu: it opens in the first one.
    fn toggle_menu(&mut self, cx: &mut Context<Self>) {
        self.pane_open = self.tab.is_some() || !self.pane_open;
        if self.tab.is_some() {
            self.enter_tab(None, None, cx);
        }
        cx.notify();
    }

    pub fn title_bar(&self, colors: Colors, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let home = TabViewItem::new("home").header(tr!("Connections")).icon(glyphs::HOME).closable(false);
        let open = self.tabs.iter().filter_map(|tab| self.items.iter().find(|i| i.id == tab.id));
        let tabs = open.map(|item| {
            TabViewItem::new(item.id.clone())
                .header(item.name.clone())
                .icon(div().size(px(16.0)).child(picture(&self.icons, item, 16.0, colors)).into_any_element())
        });
        let terminal =
            self.dock.is_open().then(|| TabViewItem::new(DOCK).header(tr!("Terminal")).icon(glyphs::COMMAND_PROMPT));
        let count = 1 + self.tabs.len() + usize::from(terminal.is_some());
        let selected = (0..count).find(|i| self.tab_at(*i) == self.tab).unwrap_or(0);
        let (select, close) = (cx.entity(), cx.entity());
        let tabs = TabView::new("tabs")
            .items(std::iter::once(home).chain(tabs).chain(terminal))
            .selected_index(Some(selected))
            .width_mode(TabViewWidthMode::Equal)
            .add_tab_button_visible(false)
            .on_selection_changed(move |index, _, cx| {
                select.update(cx, |hub, cx| {
                    let id = hub.tab_at(index);
                    if id != hub.tab {
                        hub.enter_tab(id, None, cx);
                    }
                })
            })
            .on_tab_close_requested(move |index, _, cx| {
                close.update(cx, |hub, cx| match hub.tab_at(index) {
                    Some(id) if id == DOCK => hub.close_terminal(cx),
                    Some(_) => hub.close_tab(index - 1, cx),
                    None => {}
                })
            });
        // The rest of the bar moves the window.
        let room = f32::from(window.viewport_size().width) - 400.0;
        let width = (TAB_WIDTH * count as f32 + 24.0).min(room);
        let theme = active_theme(cx);
        // The tabs draw their own part of the line. The rest reaches the edges of the window, which cut it.
        let line = hsla(theme.color(keys::TAB_VIEW_BORDER_BRUSH));
        let line = || div().absolute().bottom_0().h(px(1.0)).bg(line);
        let menu = icon_button("menu", glyphs::GLOBAL_NAV_BUTTON, tr!("Menu"))
            .on_click(cx.listener(|hub, _, _, cx| hub.toggle_menu(cx)));
        // Beside it, the bar does not reach the edge of the window.
        let has_sidebar = cfg!(target_os = "macos") && self.pane_open && self.tab.is_none();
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
            .child(line().left(px(if has_sidebar { 0.0 } else { -100.0 })).right_0())
            .child(TitleBar::interactive(menu))
            // A window of macOS does not have the name of its program.
            .when(!cfg!(target_os = "macos"), |name| {
                name.child(img(LOGO.clone()).size(px(16.0)).flex_none())
                    .child(div().text_size(px(12.0)).child("Shellgate"))
            });
        let content = div()
            .w_full()
            .h(px(STRIP))
            .flex()
            .child(name)
            .child(TitleBar::interactive(div().flex_none().w(px(width)).h(px(STRIP)).overflow_hidden().child(tabs)))
            .child(div().relative().flex_1().h(px(STRIP)).child(line().left_0().right(px(-400.0))));
        #[cfg(target_os = "macos")]
        return crate::ui::title_bar(has_sidebar).child(content);
        #[cfg(not(target_os = "macos"))]
        TitleBar::new("title-bar")
            // By default it is taller than the tabs.
            .height(STRIP)
            .window_title_bar(true)
            .content_alignment(crate::ui::TitleBarContentAlignment::Stretch)
            .content_is_drag_region(true)
            .content(content)
    }

    /// The system of the tab that is shown.
    pub fn tab_page(&mut self, colors: Colors, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.tabs.iter().find(|t| Some(&t.id) == self.tab.as_ref())?;
        let item = self.items.iter().find(|i| i.id == tab.id)?.clone();
        let part = tab.part;
        let items = self.items.clone();
        let below = inside(tree(&items, |_| true), &item.id).unwrap_or_default();
        let is_local = item.kind == Kind::Local;
        let parts: Vec<(Part, SharedString, Glyph)> = [
            Some((Part::Overview, tr!("Overview"), glyphs::INFO)),
            item.files.then(|| (Part::Files, tr!("Files"), glyphs::FOLDER)),
            (!below.is_empty()).then(|| (Part::Inside, inside_name(&below), glyph(Kind::Container))),
            (!is_local && item.blocked.is_none()).then(|| (Part::Ports, tr!("Ports"), glyphs::ETHERNET)),
            item.logs.then(|| (Part::Log, tr!("Live log"), glyphs::DOCUMENT)),
        ]
        .into_iter()
        .flatten()
        .collect();
        let (hub, id) = (cx.entity(), item.id.clone());
        let known: Vec<Part> = parts.iter().map(|p| p.0).collect();
        let bar = SelectorBar::new("parts")
            .items(parts.into_iter().map(|(_, name, icon)| SelectorBarItem::new(name).icon(icon)))
            .selected_index(known.iter().position(|p| *p == part))
            .on_selection_changed(move |index, _, cx| {
                hub.update(cx, |hub, cx| hub.enter_tab(Some(id.clone()), known.get(index).copied(), cx))
            });
        let scroll = |id: &'static str, content: Div| {
            let content = div().w_full().px(px(24.0)).pb(px(24.0)).child(content);
            crate::ui::ScrollViewer::new(id).size_full().child(content).into_any_element()
        };
        let content = match part {
            Part::Files => self.files_page(colors, window, cx),
            Part::Inside => {
                let group = Group { id: item.id.clone(), name: "".into(), count: 0, systems: below };
                let list = self.branches(vec![group], &item.id, true, colors, window, cx);
                let content = div().w_full().px(px(24.0)).pb(px(96.0)).child(list);
                crate::ui::ScrollViewer::new("inside")
                    .track_scroll(&self.tree.scroll)
                    .size_full()
                    .child(content)
                    .into_any_element()
            }
            Part::Ports => {
                let ports = self.ports_section(&item, colors, cx).map(|p| panel(None, p, colors).max_w(px(640.0)));
                scroll("ports", div().children(ports))
            }
            Part::Log => {
                let log = self.tabs.iter().find(|t| t.id == item.id).and_then(|t| t.log.as_ref());
                log.map_or_else(|| div().into_any_element(), |log| log.render(colors, cx))
            }
            Part::Overview => scroll("overview", self.overview(&item, colors, cx)),
        };
        let shown = format!("{}/{part:?}", item.id);
        let page = div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.tab_header(&item, colors, cx))
            .child(div().px(px(16.0)).child(bar))
            .children(self.error_bar(cx).map(|e| div().px(px(24.0)).pt(px(8.0)).child(e)))
            .child(div().flex_1().min_h(px(0.0)).pt(px(12.0)).overflow_hidden().child(enter(shown, content)));
        Some(page.into_any_element())
    }

    fn tab_header(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let detail = [text::kind(item.kind).to_string(), item.detail.clone()];
        let detail = detail.into_iter().filter(|d| !d.is_empty()).collect::<Vec<_>>().join("  ·  ");
        let title = div()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .child(div().truncate().text_size(px(20.0)).line_height(px(28.0)).child(item.name.clone()))
            .child(div().truncate().text_size(px(12.0)).text_color(colors.secondary).child(detail));
        let refresh = item.source.clone().map(|source| {
            let busy = self.is_refreshing(std::slice::from_ref(&source));
            let refresh = cx.listener(move |hub, _, _, cx| hub.refresh(vec![source.clone()], cx));
            icon_button("refresh-tab", glyphs::REFRESH, tr!("Refresh")).disabled(busy).on_click(refresh)
        });
        div()
            .id("tab-header")
            .flex()
            .items_center()
            .gap(px(12.0))
            .px(px(24.0))
            .pt(px(20.0))
            .pb(px(8.0))
            .child(picture(&self.icons, item, 44.0, colors))
            .child(title)
            .children(live::state(item, colors))
            .children(item.production.then(|| production(colors)))
            .child(div().flex_1())
            .children(refresh)
            .child(self.edit_buttons(item, cx))
            .children(self.environment_button(item, cx))
            .children(self.scripts_button(item, cx))
            .child(self.terminal_button(item, cx))
    }

    fn overview(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> Div {
        let blocked = self.blocked_bar(item, cx);
        let path = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.path(item, colors, cx))
            .child(self.diagnose_button(item, cx));
        let facts = self.facts(item, colors);
        let column = || div().flex_1().min_w(px(300.0)).flex().flex_col().gap(px(12.0));
        let left = column().child(panel(Some(tr!("Path")), path, colors)).children((!facts.is_empty()).then(|| {
            let facts = div().flex().flex_col().gap(px(12.0)).children(facts);
            panel(Some(tr!("Information")), facts, colors)
        }));
        let actions = (!item.actions.is_empty())
            .then(|| panel(Some(tr!("Actions")), div().child(self.action_buttons(item, cx)), colors));
        let project = self.project_section(item, colors, cx).map(|p| panel(Some(tr!("Project")), p, colors));
        let right = column().children(actions).children(project).child(panel(
            Some(tr!("Tools")),
            self.tools(item, colors, cx),
            colors,
        ));
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .children(blocked)
            .children(self.metrics_section(item, colors, cx).map(|m| panel(Some(tr!("Metrics")), m, colors)))
            .child(div().flex().flex_wrap().items_start().gap(px(12.0)).child(left).child(right))
    }
}

fn inside_name(below: &[Branch]) -> SharedString {
    let container = |b: &Branch| matches!(b.spot.kind, Some(Kind::Container | Kind::Service));
    if below.iter().all(container) { tr!("Containers") } else { tr!("Systems inside") }
}

fn panel(title: Option<SharedString>, content: Div, colors: Colors) -> Div {
    div()
        .w_full()
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(colors.stroke)
        .bg(colors.card)
        .children(title.map(|t| div().font_weight(gpui::FontWeight::SEMIBOLD).child(t)))
        .child(content)
}

/// An icon and a word.
pub fn labelled(icon: Glyph, label: SharedString) -> AnyElement {
    div().flex().items_center().gap(px(8.0)).child(FontIcon::new(icon).font_size(16.0)).child(label).into_any_element()
}

pub fn button(id: &'static str, icon: Glyph, label: SharedString) -> Button {
    Button::new(id).accessibility_label(label.clone()).content(labelled(icon, label))
}
