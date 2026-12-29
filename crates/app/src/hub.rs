use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{
    AnyElement, App, AsyncApp, Context, Hsla, Image, IntoElement, MouseButton, ParentElement, Render, SharedString,
    Styled, WeakEntity, Window, div, prelude::*, px, relative,
};
use gpui_winui::{
    AutoSuggestBox, Button, Expander, FontIcon, HorizontalAlignment, InfoBar, InfoBarSeverity, KeyboardAccelerator,
    NavigationView, NavigationViewBackButtonVisible, NavigationViewItem, ProgressRing, ScrollViewer, TitleBar,
    TitleBarContentAlignment, ToggleButton, TreeView, TreeViewNode, active_theme,
    icons::{Glyph, glyphs},
    paint::hsla,
    theme::{Color, keys},
};
use shellgate_core::{
    Branch, Catalog, Conflict, Entrance, Ide, Item, Kind, Outcome, Script, Settings, Side, Workspace, distributions,
    ides, open_in_terminal, remote_url, sync, tree,
};

use crate::{
    agents::Agents,
    cleanup::Cleanup,
    details::Diagnosis,
    files::Browser,
    form::Form,
    icons::{self, IconChoice},
    live::{self, Request, Source},
    log::LogView,
    many::Many,
    motion::{Pane, Wheel, clip, enter},
    ports::Ports,
    project::ProjectView,
    settings::{NewVault, Section},
    text,
};

const KINDS: [Kind; 8] =
    [Kind::Server, Kind::Container, Kind::Service, Kind::Kubernetes, Kind::Aws, Kind::Shell, Kind::Local, Kind::Other];
const LIST: &str = "list";
const SETTINGS: &str = "settings";
const FILES: &str = "files";
const CLEANUP: &str = "cleanup";
const MANY: &str = "many";
const ROW_HEIGHT: f32 = 48.0;
/// What a tree puts around its lines, and before those of each level.
const TREE_MARGIN: f32 = 60.0;
const TREE_INDENT: f32 = 16.0;
const RECENT: usize = 3;
/// With more connections than these, a filter alone does not unfold them all.
const FEW: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    List,
    Files,
    Many,
    Cleanup,
    Settings,
}

/// A question to answer before a synchronization can end.
pub struct Question {
    pub vault: PathBuf,
    pub conflict: Conflict,
    pub side: Side,
}

pub struct Hub {
    pub settings: Settings,
    pub catalog: Option<Arc<Catalog>>,
    /// Addresses of the repositories of the active workspace.
    pub remotes: Vec<String>,
    pub items: Rc<Vec<Item>>,
    loading: bool,
    pub syncing: bool,
    pub questions: Vec<Question>,
    pub error: Option<SharedString>,
    section: Option<Kind>,
    page: Page,
    /// The open section of the settings.
    pub configuring: Option<Section>,
    pub new_vault: NewVault,
    pub form: Option<Form>,
    pub diagnosis: Option<Diagnosis>,
    pub deleting: Option<Item>,
    /// The repository of the selected connection.
    pub project: Option<ProjectView>,
    pub ports: Ports,
    /// The icons chosen for the connections, by id.
    pub icons: Rc<HashMap<String, Arc<Image>>>,
    pub icon: IconChoice,
    pub many: Many,
    /// The scripts of the workspace, and the one to confirm with its connection.
    pub scripts: Vec<Script>,
    pub running: Option<(Item, Script)>,
    pub ides: Vec<Ide>,
    /// The WSL distributions of this PC.
    pub distributions: Vec<String>,
    /// Whether the agent of a distribution is being changed.
    pub bridging: bool,
    /// The sources asked since the program started, by id.
    pub live: HashMap<String, Source>,
    pub confirming: Option<Request>,
    /// The connection whose action has not ended yet.
    pub acting: Option<String>,
    /// The number of tasks being chosen for the selected service.
    pub scale: Option<u32>,
    pub log: Option<LogView>,
    pub cleanup: Cleanup,
    pub agents: Agents,
    pub browser: Browser,
    query: SharedString,
    /// The categories that the user closed, by id.
    closed: HashSet<String>,
    /// The sections of the details that are not as they start.
    folded: HashSet<&'static str>,
    /// The width of the lists. A tree would make its lines only as wide as their content.
    list_width: Rc<Cell<f32>>,
    pub selected: Option<String>,
    pane_open: bool,
    pub pane: Pane,
    wheel: Wheel,
}

impl Hub {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (settings, error) = match Settings::load() {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(error.to_string().into())),
        };
        let mut hub = Self {
            settings,
            catalog: None,
            remotes: Vec::new(),
            items: Rc::default(),
            loading: false,
            syncing: false,
            questions: Vec::new(),
            error,
            section: None,
            page: Page::List,
            configuring: None,
            new_vault: NewVault::default(),
            form: None,
            diagnosis: None,
            deleting: None,
            project: None,
            ports: Ports::default(),
            icons: Rc::default(),
            icon: IconChoice::default(),
            many: Many::default(),
            scripts: Vec::new(),
            running: None,
            ides: ides(),
            distributions: Vec::new(),
            bridging: false,
            live: HashMap::new(),
            confirming: None,
            acting: None,
            scale: None,
            log: None,
            cleanup: Cleanup::default(),
            agents: Agents::default(),
            browser: Browser::default(),
            query: "".into(),
            closed: HashSet::new(),
            folded: HashSet::new(),
            list_width: Rc::default(),
            selected: None,
            pane_open: true,
            pane: Pane::default(),
            wheel: Wheel::default(),
        };
        if hub.error.is_none() {
            hub.reload(cx);
            hub.sync(cx);
        }
        Self::refresh_forever(cx);
        let work = cx.background_spawn(async { distributions() });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let found = work.await;
            let _ = hub.update(cx, |hub, _| hub.distributions = found);
        })
        .detach();
        hub
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let load = cx.background_spawn(async {
            let workspace = Workspace::choose(None, None).map_err(|e| e.to_string())?;
            let remotes = workspace.vaults.iter().filter_map(|v| remote_url(v)).collect::<Vec<_>>();
            let catalog = Catalog::load(&workspace).map_err(|e| e.to_string())?;
            let items = catalog.items();
            let icons = icons::load(&catalog, &items);
            let agents = Agents::load(&workspace)?;
            Ok::<_, String>((items, icons, catalog.scripts(), Arc::new(catalog), remotes, agents))
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let loaded = load.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.loading = false;
                match loaded {
                    Ok((items, icons, scripts, catalog, remotes, agents)) => {
                        hub.agents = agents;
                        hub.icons = Rc::new(icons.into_iter().collect());
                        hub.scripts = scripts;
                        (hub.items, hub.catalog, hub.remotes) = (Rc::new(items), Some(catalog), remotes);
                        hub.load_project(cx);
                        hub.load_ports();
                        if hub.page == Page::Cleanup {
                            hub.search_stale(cx);
                        }
                    }
                    Err(error) => {
                        // Never show the connections of another workspace.
                        (hub.items, hub.catalog, hub.scripts) = (Rc::default(), None, Vec::new());
                        hub.error = Some(error.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Sends and receives the changes of all the vaults, with the answers given so far.
    pub fn sync(&mut self, cx: &mut Context<Self>) {
        let vaults = match std::env::var_os("SHELLGATE_VAULT") {
            Some(_) => Vec::new(),
            None => self.settings.active().vaults.clone(),
        };
        if vaults.is_empty() || self.syncing {
            return;
        }
        self.syncing = true;
        let answers: Vec<(PathBuf, (Conflict, Side))> =
            self.questions.drain(..).map(|q| (q.vault, (q.conflict, q.side))).collect();
        let work = cx.background_spawn(async move {
            let mut questions = Vec::new();
            let mut error = None;
            for vault in vaults {
                let choices: Vec<_> = answers.iter().filter(|(v, _)| *v == vault).map(|(_, c)| c.clone()).collect();
                match sync(&vault, &choices) {
                    Ok(Outcome::Synced { .. }) => {}
                    Ok(Outcome::Conflicts(conflicts)) => {
                        questions.extend(conflicts.into_iter().map(|conflict| Question {
                            vault: vault.clone(),
                            conflict,
                            side: Side::Local,
                        }))
                    }
                    Err(e) => error = Some(text::sync_error(&e)),
                }
            }
            (questions, error)
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let (questions, error) = work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.syncing = false;
                hub.questions = questions;
                hub.error = error.or(hub.error.take());
                hub.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Runs a change of the vault in the background, then shows and sends it.
    pub fn change<E: ToString + Send + 'static>(
        &mut self,
        work: impl FnOnce(&Catalog) -> Result<Option<String>, E> + Send + 'static,
        explain: fn(&E) -> SharedString,
        cx: &mut Context<Self>,
    ) {
        let Some(catalog) = self.catalog.clone() else { return };
        let work = cx.background_spawn(async move { work(&catalog) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                match result {
                    Ok(selected) => {
                        (hub.form, hub.error, hub.selected) = (None, None, selected);
                        hub.reload(cx);
                        hub.sync(cx);
                    }
                    Err(error) => hub.error = Some(explain(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open(&mut self, item: &Item, entrance: &Entrance, cx: &mut Context<Self>) {
        self.select(Some(item.id.clone()), cx);
        self.error = match (&item.blocked, &self.catalog) {
            (Some(reason), _) => Some(text::blocked(reason)),
            (None, Some(catalog)) => {
                open_in_terminal(catalog.workspace(), item, entrance).map_err(|e| e.to_string().into()).err()
            }
            (None, None) => None,
        };
        cx.notify();
    }

    /// Shows the files of a connection.
    pub fn show_files_of(&mut self, item: &Item, cx: &mut Context<Self>) {
        self.select(None, cx);
        self.page = Page::Files;
        self.browse(item, cx);
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// After the side pane has closed.
    pub fn leave_pane(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.select(None, cx);
        cx.notify();
    }

    fn select(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.pane.keep();
        if self.selected != id {
            (self.selected, self.form, self.diagnosis, self.scale) = (id, None, None, None);
            self.load_project(cx);
            self.load_ports();
        }
    }

    /// Whether the search and the filter want a connection.
    fn is_wanted(&self, item: &Item, query: &str) -> bool {
        self.section.is_none_or(|s| s == item.kind)
            && [&item.name, &item.group, &item.detail]
                .into_iter()
                .chain(&item.tags)
                .chain(&item.notes)
                .any(|t| t.to_lowercase().contains(query))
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
                        .placeholder(tr!("Search by name, host, group or tag"))
                        .accessibility_label(tr!("Search connections"))
                        .query_icon(glyphs::SEARCH)
                        .keyboard_accelerator(KeyboardAccelerator::control("K"))
                        .on_text_changed(move |text, _, _, cx| {
                            let text = text.clone();
                            search.update(cx, |hub, cx| {
                                hub.query = text;
                                hub.closed.clear();
                                cx.notify();
                            })
                        }),
                )),
            )
    }

    fn navigation(&self, content: AnyElement, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = [
            NavigationViewItem::new(LIST, tr!("Connections")).icon(glyphs::HOME),
            NavigationViewItem::new(FILES, tr!("Files")).icon(glyphs::FOLDER),
            NavigationViewItem::new(MANY, tr!("Several systems")).icon(glyphs::BULLETED_LIST),
        ];
        let (select, pane) = (cx.entity(), cx.entity());
        NavigationView::new("navigation")
            .back_button_visible(NavigationViewBackButtonVisible::Collapsed)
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
            // The one of the library cannot be translated.
            .settings_visible(false)
            .footer_menu_items([
                NavigationViewItem::new(CLEANUP, tr!("Clean up vault")).icon(glyphs::BROOM),
                NavigationViewItem::new(SETTINGS, tr!("Settings")).icon(glyphs::SETTINGS),
            ])
            .selected(Some(match self.page {
                Page::Settings => SETTINGS,
                Page::Cleanup => CLEANUP,
                Page::Files => FILES,
                Page::Many => MANY,
                Page::List => LIST,
            }))
            .on_selection_changed(move |event, _, cx| {
                select.update(cx, |hub, cx| {
                    hub.page = match event.selected_key.as_ref() {
                        SETTINGS => Page::Settings,
                        CLEANUP => Page::Cleanup,
                        FILES => Page::Files,
                        MANY => Page::Many,
                        _ => Page::List,
                    };
                    (hub.log, hub.configuring) = (None, None);
                    if hub.page == Page::Cleanup {
                        hub.search_stale(cx);
                    }
                    if hub.page == Page::Files {
                        hub.show_files(cx);
                    }
                    hub.select(None, cx);
                    cx.notify();
                })
            })
            .content(content)
    }

    fn list(&self, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let query = self.query.to_lowercase();
        let branches = tree(&self.items, |i| self.is_wanted(i, &query));
        let recent = self.recent();
        let has_vaults = !self.settings.active().vaults.is_empty();
        let mut actions = div().flex().items_center().gap(px(4.0));
        if self.syncing {
            actions = actions
                .child(ProgressRing::new("syncing").size(px(16.0)))
                .child(div().px(px(4.0)).text_color(colors.secondary).child(tr!("Syncing")));
        }
        // In the general list it would question every system at once.
        let sources = if self.section.is_some() { self.sources(self.section) } else { Vec::new() };
        if !sources.is_empty() {
            let refreshing = self.is_refreshing(&sources);
            let asked = sources.clone();
            actions = actions
                .children(refreshing.then(|| ProgressRing::new("refreshing").size(px(16.0))))
                .child(div().text_size(px(12.0)).text_color(colors.secondary).child(self.freshness(&sources)))
                .child(
                    Button::new("refresh")
                        .content(tr!("Refresh"))
                        .disabled(refreshing)
                        .on_click(cx.listener(move |hub, _, _, cx| hub.refresh(asked.clone(), cx))),
                );
        }
        if has_vaults {
            actions = actions.child(icon_button("new", glyphs::ADD, tr!("New SSH connection")).on_click(cx.listener(
                |hub, _, _, cx| {
                    hub.select(None, cx);
                    hub.form = hub.catalog.as_ref().and_then(|c| Form::new(c));
                    cx.notify();
                },
            )));
        }
        let (glyph, label) =
            if has_vaults { (glyphs::SYNC, tr!("Sync")) } else { (glyphs::REFRESH, tr!("Reload the vault")) };
        actions = actions.child(icon_button("reload", glyph, label).disabled(self.syncing).on_click(cx.listener(
            |hub, _, _, cx| {
                hub.error = None;
                hub.reload(cx);
                hub.sync(cx);
            },
        )));
        let mut page = page(tr!("Connections"), Some(actions));
        // The form shows its own errors.
        if self.form.is_none() {
            page = page.children(self.error_bar(cx));
        }
        page = page.children(self.refresh_errors(&sources));
        let unreadable = self.catalog.as_ref().map_or(0, |c| c.unreadable());
        if unreadable > 0 {
            page = page.child(
                InfoBar::new("unreadable")
                    .severity(InfoBarSeverity::Warning)
                    .title(tr!("Unreadable entries: %{count}", count = unreadable))
                    .message(tr!("They belong to another user or role of the vault, or they are damaged."))
                    .closable(false)
                    .open(true),
            );
        }
        if self.loading && self.items.is_empty() {
            return page
                .child(div().flex().justify_center().p(px(48.0)).child(ProgressRing::new("loading")))
                .into_any_element();
        }
        page = page.children(self.open_tunnels(colors, cx)).child(self.filters(cx));
        if !recent.is_empty() {
            let cards = recent.into_iter().enumerate().map(|(i, item)| self.recent_card(i, item, colors, cx));
            page = page
                .child(div().text_color(colors.secondary).child(tr!("Recent")))
                .child(div().flex().gap(px(8.0)).pb(px(12.0)).children(cards));
        }
        if branches.is_empty() && self.error.is_none() {
            page = page.child(div().text_color(colors.secondary).child(tr!("No connection matches the search.")));
        }
        let found = branches.iter().map(|b| b.count).sum::<usize>();
        let is_open = !query.is_empty() || (self.section.is_some() && found <= FEW);
        page.children(branches.into_iter().map(|b| self.category(b, is_open, colors, cx))).into_any_element()
    }

    /// The kinds of connection there are, to show one at a time.
    fn filters(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filter = |kind: Option<Kind>, label: String| {
            let id = SharedString::from(format!("filter/{kind:?}"));
            let hub = cx.entity();
            ToggleButton::new(id).checked(self.section == kind).content(SharedString::from(label)).on_change(
                move |_, _, cx| {
                    hub.update(cx, |hub, cx| {
                        // A second click on a filter removes it.
                        hub.section = kind.filter(|_| hub.section != kind);
                        hub.closed.clear();
                        cx.notify();
                    })
                },
            )
        };
        let kinds = KINDS.into_iter().filter_map(|kind| {
            let count = self.items.iter().filter(|i| i.kind == kind).count();
            (count > 0).then(|| filter(Some(kind), format!("{}  {count}", text::kind(kind))))
        });
        div().flex().flex_wrap().gap(px(6.0)).pb(px(8.0)).child(filter(None, tr!("All").into())).children(kinds)
    }

    pub fn error_bar(&self, cx: &mut Context<Self>) -> Option<InfoBar> {
        let hub = cx.entity();
        self.error.as_ref().map(|error| {
            InfoBar::new("error")
                .severity(InfoBarSeverity::Error)
                .title(tr!("Something went wrong"))
                .message(error.clone())
                .open(true)
                .on_close(move |_, cx| {
                    hub.update(cx, |hub, cx| {
                        hub.error = None;
                        cx.notify();
                    })
                })
        })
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
            .child(picture(&self.icons, &item, 20.0))
            .child(two_lines(item.name.clone(), format!("{} · {}", item.group, used(&item)), colors));
        div().flex_1().min_w(px(0.0)).child(
            Button::new(("recent", index))
                .stretch(true)
                .accessibility_label(tr!("Open %{name}", name = item.name))
                .content(content.into_any_element())
                .on_click(cx.listener(move |hub, _, _, cx| hub.open(&item, &Entrance::default(), cx))),
        )
    }

    /// A category of the vault, with what is in it. `is_open` is for the systems.
    fn category(
        &self,
        branch: Branch,
        is_open: bool,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = branch.spot.id;
        let name = if branch.spot.name.is_empty() { tr!("No group") } else { branch.spot.name.into() };
        let expanded = !self.closed.contains(&id);
        let header = div().flex().items_center().gap(px(12.0)).child(name.clone()).child(small(branch.count, colors));
        let (hub, key) = (cx.entity(), id.clone());
        let mut expander = Expander::new(SharedString::from(id.clone()))
            .accessibility_label(name.clone())
            .header(header.into_any_element())
            .padding(Default::default())
            .expanded(expanded)
            .w_full()
            .on_expanded_change(move |on, _, cx| {
                hub.update(cx, |hub, cx| {
                    match on {
                        true => hub.closed.remove(&key),
                        false => hub.closed.insert(key.clone()),
                    };
                    cx.notify();
                })
            });
        if expanded {
            // The tree remembers what the user opens, for each filter.
            let tree_id = format!("{id}/{:?}/{}", self.section, self.query.is_empty());
            let nodes = branch.children.into_iter().map(|b| self.node(b, 0, is_open, colors, cx)).collect::<Vec<_>>();
            expander = expander.content(self.systems(tree_id, name, nodes, cx).into_any_element());
        }
        expander
    }

    fn node(
        &self,
        branch: Branch,
        depth: usize,
        is_open: bool,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> TreeViewNode {
        let list = self.list_width.clone();
        let width = move || px((list.get() - TREE_MARGIN - TREE_INDENT * depth as f32).max(0.0));
        let Branch { spot, item, count, children } = branch;
        let node = TreeViewNode::new(spot.id, spot.name.clone()).expanded(is_open);
        let node = match item.cloned() {
            Some(item) => {
                let (hub, icons) = (cx.entity(), self.icons.clone());
                node.content(move |_, _| {
                    let line = row(&item, count, &icons, colors, hub.clone());
                    div().w(width()).child(line).into_any_element()
                })
            }
            None => node.content(move |_, _| {
                let icon = spot.kind.map(|k| FontIcon::new(glyph(k)).font_size(16.0));
                let line = div().h(px(ROW_HEIGHT)).flex().items_center().gap(px(12.0)).children(icon);
                line.child(spot.name.clone()).child(small(count, colors)).into_any_element()
            }),
        };
        node.children(children.into_iter().map(|b| self.node(b, depth + 1, is_open, colors, cx)))
    }

    fn systems(
        &self,
        id: String,
        label: SharedString,
        nodes: Vec<TreeViewNode>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let hub = cx.entity();
        let systems = TreeView::new(SharedString::from(id), nodes)
            .accessibility_label(label)
            .selected(self.selected.iter().map(|id| id.clone().into()))
            .on_selection_changed(move |keys, _, cx| {
                let id = keys.first().map(|k| k.to_string());
                hub.update(cx, |hub, cx| {
                    hub.select(id, cx);
                    cx.notify();
                })
            });
        let selected = self.items.iter().find(|i| Some(&i.id) == self.selected.as_ref()).cloned();
        let width = self.list_width.clone();
        let measure = move |bounds: gpui::Bounds<gpui::Pixels>, window: &mut Window, _: &mut App| {
            let new = f32::from(bounds.size.width);
            if width.replace(new) != new {
                window.on_next_frame(|window, _| window.refresh());
            }
        };
        div()
            .relative()
            .w_full()
            .py(px(4.0))
            .child(gpui::canvas(measure, |_, _, _, _| {}).absolute().top_0().left_0().w_full().h_0())
            .on_key_down(cx.listener(move |hub, event: &gpui::KeyDownEvent, _, cx| {
                if let Some(item) = selected.as_ref().filter(|_| event.keystroke.key == "enter") {
                    hub.open(item, &Entrance::default(), cx);
                }
            }))
            .child(systems)
    }

    /// A part of the details that can be closed.
    pub fn fold(
        &self,
        id: &'static str,
        title: SharedString,
        starts_open: bool,
        content: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Expander {
        let expanded = starts_open != self.folded.contains(id);
        let hub = cx.entity();
        let expander = Expander::new(id)
            .header(title)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .expanded(expanded)
            .w_full()
            .on_expanded_change(move |_, _, cx| {
                hub.update(cx, |hub, cx| {
                    if !hub.folded.remove(id) {
                        hub.folded.insert(id);
                    }
                    cx.notify();
                })
            });
        if expanded { expander.content(content.into_any_element()) } else { expander }
    }
}

impl Render for Hub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Colors::of(cx);
        let scroll =
            |id: &'static str, page: AnyElement| ScrollViewer::new(id).size_full().child(page).into_any_element();
        let page = match (&self.log, self.page) {
            (Some(log), _) => log.render(colors, cx),
            (None, Page::Settings) => scroll("settings", self.settings_page(colors, cx)),
            (None, Page::Cleanup) => scroll("cleanup", self.cleanup_page(colors, cx).into_any_element()),
            (None, Page::Files) => self.files_page(colors, window, cx),
            (None, Page::Many) => self.many_page(colors, cx),
            (None, Page::List) => scroll("list", self.list(colors, cx)),
        };
        let shown = match (&self.log, self.page) {
            (Some(_), _) => "log".to_string(),
            (None, Page::Settings) => format!("settings/{:?}", self.configuring),
            (None, page) => format!("{page:?}"),
        };
        // Logs have long lines.
        let side = self.log.is_none().then(|| self.side_pane(colors, cx)).flatten();
        let width = self.pane.width(side.is_some(), window, cx);
        let content = div()
            .size_full()
            .flex()
            .child(div().flex_1().min_w(px(0.0)).h_full().overflow_hidden().child(enter(shown, page)))
            .children(side.map(|side| clip(width, side)))
            .children(self.dialogs(colors, cx))
            .into_any_element();
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(14.0))
            .text_color(colors.primary)
            .on_key_down(cx.listener(|hub, event: &gpui::KeyDownEvent, _, cx| {
                // Not a form, which may have something written in it.
                let details = hub.selected.is_some() && hub.form.is_none() && hub.log.is_none();
                if details && event.keystroke.key == "escape" {
                    hub.close_pane(cx);
                }
            }))
            .child(self.wheel.layer())
            .child(self.title_bar(cx))
            .child(div().flex_1().min_h(px(0.0)).child(self.navigation(content, cx)))
    }
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub primary: Hsla,
    pub secondary: Hsla,
    pub stroke: Hsla,
    pub card: Hsla,
    pub success: Color,
    pub critical: Color,
}

impl Colors {
    pub fn of(cx: &App) -> Self {
        let theme = active_theme(cx);
        Self {
            primary: hsla(theme.color(keys::TEXT_FILL_COLOR_PRIMARY)),
            secondary: hsla(theme.color(keys::TEXT_FILL_COLOR_SECONDARY)),
            stroke: hsla(theme.color(keys::CARD_STROKE_COLOR_DEFAULT)),
            card: hsla(theme.color(keys::CARD_BACKGROUND_FILL_COLOR_DEFAULT)),
            success: theme.color(keys::SYSTEM_FILL_COLOR_SUCCESS),
            critical: theme.color(keys::SYSTEM_FILL_COLOR_CRITICAL),
        }
    }
}

fn small(count: usize, colors: Colors) -> gpui::Div {
    div().text_size(px(12.0)).text_color(colors.secondary).child(count.to_string())
}

/// `count` is that of the connections below it.
fn row(
    item: &Item,
    count: usize,
    icons: &HashMap<String, Arc<Image>>,
    colors: Colors,
    hub: gpui::Entity<Hub>,
) -> AnyElement {
    let (open, double) = (item.clone(), item.clone());
    let double_hub = hub.clone();
    let detail = if item.detail.is_empty() { item.path.join(" › ") } else { item.detail.clone() };
    let mut row = div()
        .w_full()
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(picture(icons, item, 16.0))
        .child(two_lines(item.name.clone(), detail, colors))
        .child(div().flex_1())
        // The state of a stack already says how many.
        .children((count > 0 && item.state.is_none()).then(|| small(count, colors)))
        .children(live::state(item, colors))
        .children(item.production.then(|| production(colors)))
        .children(item.tags.iter().map(|t| div().text_size(px(12.0)).text_color(colors.secondary).child(t.clone())))
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            if event.click_count == 2 {
                double_hub.update(cx, |hub, cx| hub.open(&double, &Entrance::default(), cx));
            }
        });
    if item.blocked.is_none() {
        row = row.child(
            Button::new(SharedString::from(format!("terminal/{}", item.id)))
                .subtle()
                .tab_stop(false)
                .accessibility_label(tr!("Open a terminal on %{name}", name = item.name))
                .content(tr!("Terminal"))
                .on_click(move |_, _, cx| hub.update(cx, |hub, cx| hub.open(&open, &Entrance::default(), cx))),
        );
    }
    row.into_any_element()
}

pub fn page(title: SharedString, actions: Option<gpui::Div>) -> gpui::Div {
    div().w_full().flex().flex_col().gap(px(8.0)).p(px(24.0)).child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .pb(px(8.0))
            .child(div().text_size(px(28.0)).child(title))
            .children(actions),
    )
}

pub fn icon_button(id: &'static str, glyph: Glyph, label: SharedString) -> Button {
    Button::new(id).subtle().accessibility_label(label).content(FontIcon::new(glyph).font_size(16.0).into_any_element())
}

pub fn production(colors: Colors) -> gpui::Div {
    div()
        .flex_none()
        .px(px(8.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(hsla(colors.critical))
        .text_color(hsla(colors.critical))
        .text_size(px(12.0))
        .child(tr!("Production"))
}

pub fn two_lines(first: impl Into<SharedString>, second: impl Into<SharedString>, colors: Colors) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.0))
        .line_height(relative(1.4))
        .child(div().truncate().child(first.into()))
        .child(div().truncate().text_size(px(12.0)).text_color(colors.secondary).child(second.into()))
}

pub fn field(label: SharedString, value: &str, colors: Colors) -> Option<gpui::Div> {
    (!value.is_empty()).then(|| {
        div()
            .flex()
            .flex_col()
            .child(div().text_size(px(12.0)).text_color(colors.secondary).child(label))
            .child(value.to_string())
    })
}

pub fn used(item: &Item) -> SharedString {
    item.last_used.map(|t| text::ago(now().saturating_sub(t))).unwrap_or_default()
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The icon chosen for a connection, or the one of its kind.
pub fn picture(icons: &HashMap<String, Arc<Image>>, item: &Item, size: f32) -> AnyElement {
    match icons.get(&item.id) {
        Some(icon) => gpui::img(icon.clone()).size(px(size)).flex_none().into_any_element(),
        None => FontIcon::new(glyph(item.kind)).font_size(size).into_any_element(),
    }
}

pub fn glyph(kind: Kind) -> Glyph {
    match kind {
        Kind::Server => glyphs::REMOTE,
        Kind::Container => glyphs::PACKAGE,
        Kind::Service => glyphs::LIBRARY,
        Kind::Kubernetes => glyphs::NETWORK,
        Kind::Aws => glyphs::CLOUD,
        Kind::Local => glyphs::PC1,
        Kind::Shell => Glyph::new('\u{E756}'),
        Kind::Other => glyphs::LINK,
    }
}
