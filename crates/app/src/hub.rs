use std::{
    collections::HashSet,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{
    AnyElement, App, AsyncApp, ClipboardItem, Context, Hsla, IntoElement, MouseButton, ParentElement, Render,
    SharedString, Styled, WeakEntity, Window, div, prelude::*, px,
};
use gpui_winui::{
    AutoSuggestBox, Button, Expander, FontIcon, InfoBar, InfoBarSeverity, KeyboardAccelerator, ListView,
    NavigationView, NavigationViewBackButtonVisible, NavigationViewItem, ProgressRing, ScrollViewer, TitleBar,
    TitleBarContentAlignment, active_theme,
    icons::{Glyph, glyphs},
    paint::hsla,
    theme::keys,
};
use shellgate_core::{Catalog, Item, Kind, Workspace, open_in_terminal};

use crate::text;

const KINDS: [Kind; 7] =
    [Kind::Server, Kind::Container, Kind::Kubernetes, Kind::Aws, Kind::Shell, Kind::Local, Kind::Other];
const ALL: &str = "all";
const ROW_HEIGHT: f32 = 52.0;
const RECENT: usize = 3;

pub struct Hub {
    items: Rc<Vec<Item>>,
    unreadable: usize,
    loading: bool,
    error: Option<String>,
    section: Option<Kind>,
    query: SharedString,
    /// Groups whose state differs from the default of their kind.
    toggled: HashSet<(Kind, String)>,
    selected: Option<String>,
    pane_open: bool,
}

struct Group {
    kind: Kind,
    name: String,
    items: Rc<Vec<Item>>,
}

impl Hub {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut hub = Self {
            items: Rc::default(),
            unreadable: 0,
            loading: false,
            error: None,
            section: None,
            query: "".into(),
            toggled: HashSet::new(),
            selected: None,
            pane_open: true,
        };
        hub.reload(cx);
        hub
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        let load = cx.background_spawn(async {
            let catalog =
                Catalog::load(&Workspace::choose(None, None).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            Ok::<_, String>((catalog.items(), catalog.unreadable()))
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let loaded = load.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.loading = false;
                match loaded {
                    Ok((items, unreadable)) => (hub.items, hub.unreadable) = (Rc::new(items), unreadable),
                    Err(error) => hub.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open(&mut self, item: &Item, cx: &mut Context<Self>) {
        self.selected = Some(item.id.clone());
        self.error = match &item.blocked {
            Some(reason) => Some(text::blocked(reason)),
            None => Workspace::choose(None, None)
                .map_err(|e| e.to_string())
                .and_then(|workspace| open_in_terminal(&workspace, item).map_err(|e| e.to_string()))
                .err(),
        };
        cx.notify();
    }

    fn visible(&self) -> impl Iterator<Item = &Item> {
        let query = self.query.to_lowercase();
        self.items.iter().filter(move |i| {
            self.section.is_none_or(|s| s == i.kind)
                && [&i.name, &i.group, &i.detail]
                    .into_iter()
                    .chain(&i.tags)
                    .chain(&i.notes)
                    .any(|t| t.to_lowercase().contains(&query))
        })
    }

    fn groups(&self) -> Vec<Group> {
        let items: Vec<&Item> = self.visible().collect();
        items
            .chunk_by(|a, b| a.kind == b.kind && a.group == b.group)
            .map(|chunk| Group {
                kind: chunk[0].kind,
                name: chunk[0].group.clone(),
                items: Rc::new(chunk.iter().map(|i| (*i).clone()).collect()),
            })
            .collect()
    }

    fn is_expanded(&self, group: &Group, count: usize) -> bool {
        let default = !self.query.is_empty() || count == 1 || matches!(group.kind, Kind::Server | Kind::Local);
        default != self.toggled.contains(&(group.kind, group.name.clone()))
    }

    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (toggle, search) = (cx.entity(), cx.entity());
        TitleBar::new("title-bar")
            .window_title_bar(true)
            .title("Shellgate")
            .back_button_visible(false)
            .pane_toggle_button_visible(true)
            .on_pane_toggle_requested(move |_, cx| {
                toggle.update(cx, |hub, cx| {
                    hub.pane_open = !hub.pane_open;
                    cx.notify();
                })
            })
            .content_alignment(TitleBarContentAlignment::Stretch)
            .content_is_drag_region(true)
            .content(
                div().w_full().child(TitleBar::interactive(
                    AutoSuggestBox::new("search")
                        .text(self.query.clone())
                        .max_width(520.0)
                        .placeholder("Cerca per nome, host, gruppo o tag")
                        .accessibility_label("Cerca connessioni")
                        .query_icon(glyphs::SEARCH)
                        .keyboard_accelerator(KeyboardAccelerator::control("K"))
                        .on_text_changed(move |text, _, _, cx| {
                            let text = text.clone();
                            search.update(cx, |hub, cx| {
                                hub.query = text;
                                hub.toggled.clear();
                                cx.notify();
                            })
                        }),
                )),
            )
    }

    fn navigation(&self, content: AnyElement, cx: &mut Context<Self>) -> impl IntoElement {
        let mut menu = vec![NavigationViewItem::new(ALL, "Tutte").icon(glyphs::HOME)];
        menu.extend(
            KINDS
                .into_iter()
                .filter(|k| self.items.iter().any(|i| i.kind == *k))
                .map(|kind| NavigationViewItem::new(format!("{kind:?}"), text::kind(kind)).icon(glyph(kind))),
        );
        let (select, pane) = (cx.entity(), cx.entity());
        NavigationView::new("navigation")
            .back_button_visible(NavigationViewBackButtonVisible::Collapsed)
            .settings_visible(false)
            .pane_toggle_button_visible(false)
            .open_pane_length(260.0)
            .pane_open(self.pane_open)
            .on_pane_open_change(move |open, _, cx| {
                pane.update(cx, |hub, cx| {
                    hub.pane_open = open;
                    cx.notify();
                })
            })
            .menu_items(menu)
            .selected(Some(self.section.map_or(ALL.to_string(), |k| format!("{k:?}"))))
            .on_selection_changed(move |event, _, cx| {
                let kind = KINDS.into_iter().find(|k| format!("{k:?}") == event.selected_key.as_ref());
                select.update(cx, |hub, cx| {
                    hub.section = kind;
                    hub.selected = None;
                    hub.toggled.clear();
                    cx.notify();
                })
            })
            .content(content)
    }

    fn list(&self, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let groups = self.groups();
        let count = groups.len();
        let recent = self.recent();
        let title = self.section.map_or("Connessioni", text::kind);
        let mut page = div().w_full().flex().flex_col().gap(px(8.0)).p(px(24.0)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pb(px(8.0))
                .child(div().text_size(px(28.0)).child(title))
                .child(
                    Button::new("reload")
                        .subtle()
                        .accessibility_label("Ricarica il vault")
                        .content(FontIcon::new(glyphs::REFRESH).font_size(16.0).into_any_element())
                        .on_click(cx.listener(|hub, _, _, cx| hub.reload(cx))),
                ),
        );
        if let Some(error) = &self.error {
            let hub = cx.entity();
            page = page.child(
                InfoBar::new("error")
                    .severity(InfoBarSeverity::Error)
                    .title("Operazione non riuscita")
                    .message(error.clone())
                    .open(true)
                    .on_close(move |_, cx| {
                        hub.update(cx, |hub, cx| {
                            hub.error = None;
                            cx.notify();
                        })
                    }),
            );
        }
        if self.unreadable > 0 {
            page = page.child(
                InfoBar::new("unreadable")
                    .severity(InfoBarSeverity::Warning)
                    .title(format!("{} voci non leggibili", self.unreadable))
                    .message("Appartengono a un altro utente o ruolo del vault, oppure sono danneggiate.")
                    .closable(false)
                    .open(true),
            );
        }
        if self.loading && self.items.is_empty() {
            return page
                .child(div().flex().justify_center().p(px(48.0)).child(ProgressRing::new("loading")))
                .into_any_element();
        }
        if !recent.is_empty() {
            let cards = recent.into_iter().enumerate().map(|(i, item)| self.recent_card(i, item, colors, cx));
            page = page
                .child(div().text_color(colors.secondary).child("Recenti"))
                .child(div().flex().gap(px(8.0)).pb(px(12.0)).children(cards));
        }
        if groups.is_empty() && self.error.is_none() {
            page =
                page.child(div().text_color(colors.secondary).child("Nessuna connessione corrisponde alla ricerca."));
        }
        page.children(groups.into_iter().map(|g| self.group(g, count, colors, cx))).into_any_element()
    }

    fn recent(&self) -> Vec<Item> {
        if self.section.is_some() || !self.query.is_empty() {
            return Vec::new();
        }
        let mut used: Vec<&Item> = self.items.iter().filter(|i| i.last_used.is_some() && i.blocked.is_none()).collect();
        used.sort_by_key(|i| std::cmp::Reverse(i.last_used));
        used.into_iter().take(RECENT).cloned().collect()
    }

    fn recent_card(
        &self,
        index: usize,
        item: Item,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let content = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.0))
            .p(px(4.0))
            .child(FontIcon::new(glyph(item.kind)).font_size(20.0))
            .child(two_lines(item.name.clone(), format!("{} · {}", item.group, used(&item)), colors));
        div().flex_1().min_w(px(0.0)).child(
            Button::new(("recent", index))
                .stretch(true)
                .accessibility_label(format!("Apri {}", item.name))
                .content(content.into_any_element())
                .on_click(cx.listener(move |hub, _, _, cx| hub.open(&item, cx))),
        )
    }

    fn group(&self, group: Group, count: usize, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let expanded = self.is_expanded(&group, count);
        let id = SharedString::from(format!("{:?}/{}", group.kind, group.name));
        let header = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(FontIcon::new(glyph(group.kind)).font_size(16.0))
            .child(if group.name.is_empty() { "Senza gruppo".to_string() } else { group.name.clone() })
            .child(div().text_size(px(12.0)).text_color(colors.secondary).child(group.items.len().to_string()));
        let key = (group.kind, group.name.clone());
        let hub = cx.entity();
        let mut expander = Expander::new(id.clone())
            .accessibility_label(group.name.clone())
            .header(header.into_any_element())
            .padding(Default::default())
            .expanded(expanded)
            .w_full()
            .on_expanded_change(move |_, _, cx| {
                let key = key.clone();
                hub.update(cx, |hub, cx| {
                    if !hub.toggled.remove(&key) {
                        hub.toggled.insert(key);
                    }
                    cx.notify();
                })
            });
        if expanded {
            expander = expander.content(self.rows(id, group.items, colors, cx).into_any_element());
        }
        expander
    }

    fn rows(
        &self,
        id: SharedString,
        items: Rc<Vec<Item>>,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let selected = items.iter().position(|i| Some(&i.id) == self.selected.as_ref());
        let (rows, labels, chosen) = (items.clone(), items.clone(), items.clone());
        let (row_hub, hub) = (cx.entity(), cx.entity());
        let enter = selected.map(|i| items[i].clone());
        let list = ListView::new(SharedString::from(format!("{id}/rows")), items.len(), move |index, _, _| {
            row(index, &rows[index], colors, row_hub.clone())
        })
        .selected(selected)
        .item_label(move |index| labels[index].name.clone().into())
        .on_selection_changed(move |event, _, cx| {
            let id = event.selected.first().map(|i| chosen[*i].id.clone());
            hub.update(cx, |hub, cx| {
                hub.selected = id;
                cx.notify();
            })
        })
        .w_full()
        .h(px(ROW_HEIGHT * items.len() as f32 + 8.0));
        div()
            .w_full()
            .on_key_down(cx.listener(move |hub, event: &gpui::KeyDownEvent, _, cx| {
                if let Some(item) = enter.as_ref().filter(|_| event.keystroke.key == "enter") {
                    hub.open(item, cx);
                }
            }))
            .child(list)
    }

    fn details(&self, item: Item, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut pane = div()
            .w(px(320.0))
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(colors.stroke)
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(two_lines(item.name.clone(), text::kind(item.kind).to_string(), colors).text_size(px(20.0)));
        if let Some(reason) = &item.blocked {
            pane = pane.child(
                InfoBar::new("blocked")
                    .severity(InfoBarSeverity::Informational)
                    .message(text::blocked(reason))
                    .closable(false)
                    .open(true),
            );
        }
        let command = format!("shellgate exec {}", item.id);
        pane = pane.child(gates(&item, colors)).children(field("Indirizzo", &item.detail, colors)).children(field(
            "Tag",
            &item.tags.join(", "),
            colors,
        ));
        pane = pane
            .children(field("Ultimo uso", &used(&item), colors))
            .children(item.notes.as_ref().and_then(|n| field("Note", n, colors)));
        let blocked = item.blocked.is_some();
        let open = Button::new("open")
            .accent()
            .stretch(true)
            .disabled(blocked)
            .content("Apri terminale")
            .on_click(cx.listener(move |hub, _, _, cx| hub.open(&item, cx)));
        let copy = Button::new("copy")
            .stretch(true)
            .disabled(blocked)
            .content("Copia comando")
            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command.clone())));
        // A stretched button also fills its parent's height, so each one gets its own.
        pane.child(div().flex_none().child(open)).child(div().flex_none().child(copy))
    }
}

impl Render for Hub {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Colors::of(cx);
        let selected = self.selected.as_ref().and_then(|id| self.items.iter().find(|i| &i.id == id)).cloned();
        let content = div()
            .size_full()
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .child(ScrollViewer::new("list").size_full().child(self.list(colors, cx))),
            )
            .children(selected.map(|item| self.details(item, colors, cx)))
            .into_any_element();
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(14.0))
            .text_color(colors.primary)
            .child(self.title_bar(cx))
            .child(div().flex_1().min_h(px(0.0)).child(self.navigation(content, cx)))
    }
}

#[derive(Clone, Copy)]
struct Colors {
    primary: Hsla,
    secondary: Hsla,
    stroke: Hsla,
}

impl Colors {
    fn of(cx: &App) -> Self {
        let theme = active_theme(cx);
        Self {
            primary: hsla(theme.color(keys::TEXT_FILL_COLOR_PRIMARY)),
            secondary: hsla(theme.color(keys::TEXT_FILL_COLOR_SECONDARY)),
            stroke: hsla(theme.color(keys::CARD_STROKE_COLOR_DEFAULT)),
        }
    }
}

fn row(index: usize, item: &Item, colors: Colors, hub: gpui::Entity<Hub>) -> AnyElement {
    let (open, double) = (item.clone(), item.clone());
    let double_hub = hub.clone();
    let detail = if item.detail.is_empty() { item.path.join(" › ") } else { item.detail.clone() };
    let mut row = div()
        .w_full()
        .h(px(ROW_HEIGHT - 4.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(FontIcon::new(glyph(item.kind)).font_size(16.0))
        .child(two_lines(item.name.clone(), detail, colors))
        .child(div().flex_1())
        .children(item.tags.iter().map(|t| div().text_size(px(12.0)).text_color(colors.secondary).child(t.clone())))
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            if event.click_count == 2 {
                double_hub.update(cx, |hub, cx| hub.open(&double, cx));
            }
        });
    if item.blocked.is_none() {
        row = row.child(
            Button::new(("terminal", index))
                .subtle()
                .tab_stop(false)
                .accessibility_label(format!("Apri terminale su {}", item.name))
                .content("Terminale")
                .on_click(move |_, _, cx| hub.update(cx, |hub, cx| hub.open(&open, cx))),
        );
    }
    row.into_any_element()
}

/// The systems crossed on the way, in order.
fn gates(item: &Item, colors: Colors) -> impl IntoElement + use<> {
    let last = item.path.len() - 1;
    div().flex().flex_col().children(
        std::iter::once("Questo PC".to_string()).chain(item.path.iter().cloned()).enumerate().map(move |(i, name)| {
            div()
                .flex()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .w(px(12.0))
                        .child(div().size(px(10.0)).mt(px(5.0)).rounded_full().border_2().border_color(colors.primary))
                        .children((i <= last).then(|| div().w(px(1.0)).h(px(18.0)).bg(colors.secondary))),
                )
                .child(div().min_w(px(0.0)).truncate().child(name))
        }),
    )
}

fn two_lines(first: String, second: String, colors: Colors) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.0))
        .child(div().truncate().child(first))
        .child(div().truncate().text_size(px(12.0)).text_color(colors.secondary).child(second))
}

fn field(label: &'static str, value: &str, colors: Colors) -> Option<gpui::Div> {
    (!value.is_empty()).then(|| {
        div()
            .flex()
            .flex_col()
            .child(div().text_size(px(12.0)).text_color(colors.secondary).child(label))
            .child(value.to_string())
    })
}

fn used(item: &Item) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    item.last_used.map(|t| text::ago(now.saturating_sub(t))).unwrap_or_default()
}

fn glyph(kind: Kind) -> Glyph {
    match kind {
        Kind::Server => glyphs::REMOTE,
        Kind::Container => glyphs::PACKAGE,
        Kind::Kubernetes => glyphs::NETWORK,
        Kind::Aws => glyphs::CLOUD,
        Kind::Local => glyphs::PC1,
        Kind::Shell => Glyph::new('\u{E756}'),
        Kind::Other => glyphs::LINK,
    }
}
