//! The tabs of the window: the connections, then one for each open system.

use std::rc::Rc;

use crate::ui::{
    self, Body, Button, FontIcon, Header, Screen, SelectorBar, SelectorBarItem, TabIcon, Tabs,
    icons::{Glyph, glyphs},
};
use gpui::{AnyElement, Context, Div, IntoElement, ParentElement, SharedString, Styled, Window, div, px};
use shellgate_core::{Branch, Item, Kind, tree};

use crate::{
    branches::Group,
    dock::DOCK,
    hub::{Colors, Hub, glyph, icon_button, logo, picture, production, tile},
    live,
    log::LogView,
    metrics::MetricsView,
    motion::enter,
    text,
};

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
    pub fn toggle_menu(&mut self, cx: &mut Context<Self>) {
        self.pane_open = self.tab.is_some() || !self.pane_open;
        if self.tab.is_some() {
            self.enter_tab(None, None, cx);
        }
        cx.notify();
    }

    pub fn strip(&self, colors: Colors, cx: &mut Context<Self>) -> Tabs {
        let home = ui::Tab {
            id: "home".into(),
            label: tr!("Connections"),
            icon: TabIcon::Glyph(glyphs::HOME),
            can_close: false,
        };
        let open = self.tabs.iter().filter_map(|tab| self.items.iter().find(|i| i.id == tab.id));
        let open = open.map(|item| {
            let picture = div().size(px(16.0)).child(picture(&self.icons, item, 16.0, colors));
            ui::Tab {
                id: item.id.clone().into(),
                label: item.name.clone().into(),
                icon: TabIcon::Picture(picture.into_any_element()),
                can_close: true,
            }
        });
        let terminal = self.dock.is_open().then(|| ui::Tab {
            id: DOCK.into(),
            label: tr!("Terminal"),
            icon: TabIcon::Glyph(glyphs::COMMAND_PROMPT),
            can_close: true,
        });
        let items: Vec<ui::Tab> = std::iter::once(home).chain(open).chain(terminal).collect();
        let (select, close) = (cx.entity(), cx.entity());
        Tabs {
            selected: (0..items.len()).find(|i| self.tab_at(*i) == self.tab).unwrap_or(0),
            items,
            on_select: Rc::new(move |index, _, cx| {
                select.update(cx, |hub, cx| {
                    let id = hub.tab_at(index);
                    if id != hub.tab {
                        hub.enter_tab(id, None, cx);
                    }
                })
            }),
            on_close: Rc::new(move |index, _, cx| {
                close.update(cx, |hub, cx| match hub.tab_at(index) {
                    Some(id) if id == DOCK => hub.close_terminal(cx),
                    Some(_) => hub.close_tab(index - 1, cx),
                    None => {}
                })
            }),
        }
    }

    /// The system of the tab that is shown.
    pub fn tab_page(&mut self, colors: Colors, window: &mut Window, cx: &mut Context<Self>) -> Option<Screen> {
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
            .child(div().px(px(16.0)).child(bar))
            .children(self.error_bar(cx).map(|e| div().px(px(24.0)).pt(px(8.0)).child(e)))
            .child(div().flex_1().min_h(px(0.0)).pt(px(12.0)).overflow_hidden().child(enter(shown, content)));
        Some(Screen {
            id: "tab".into(),
            header: Some(self.tab_header(&item, colors, cx)),
            body: Body::Whole(page.into_any_element()),
        })
    }

    fn tab_header(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> Header {
        let detail = [text::kind(item.kind).to_string(), item.detail.clone()];
        let detail = detail.into_iter().filter(|d| !d.is_empty()).collect::<Vec<_>>().join("  ·  ");
        let refresh = item.source.clone().map(|source| {
            let busy = self.is_refreshing(std::slice::from_ref(&source));
            let refresh = cx.listener(move |hub, _, _, cx| hub.refresh(vec![source.clone()], cx));
            icon_button("refresh-tab", glyphs::REFRESH, tr!("Refresh")).disabled(busy).on_click(refresh)
        });
        let state = live::state(item, colors).map(IntoElement::into_any_element);
        let (icon, kind) = (self.icons.get(&item.id).cloned(), item.kind);
        let actions = [
            refresh.map(IntoElement::into_any_element),
            Some(self.edit_buttons(item, cx).into_any_element()),
            self.environment_button(item, cx).map(IntoElement::into_any_element),
            self.scripts_button(item, cx).map(IntoElement::into_any_element),
            Some(self.terminal_button(item, cx).into_any_element()),
        ];
        Header {
            picture: Some(Box::new(move |size| match &icon {
                Some(icon) => logo(icon, size).into_any_element(),
                None => tile(kind, size, colors).into_any_element(),
            })),
            title: item.name.clone().into(),
            detail: Some(detail.into()),
            badges: state.into_iter().chain(item.production.then(|| production(colors).into_any_element())).collect(),
            actions: actions.into_iter().flatten().collect(),
            ..Default::default()
        }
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
        .child(ui::surface(colors.card, content))
}

/// An icon and a word.
pub fn labelled(icon: Glyph, label: SharedString) -> AnyElement {
    div().flex().items_center().gap(px(8.0)).child(FontIcon::new(icon).font_size(16.0)).child(label).into_any_element()
}

pub fn button(id: &'static str, icon: Glyph, label: SharedString) -> Button {
    Button::new(id).accessibility_label(label.clone()).content(labelled(icon, label))
}
