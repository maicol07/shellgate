use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::ui::{
    Body, Button, Expander, FontIcon, Header, InfoBar, InfoBarSeverity, Picture, Place, ProgressRing, SETTINGS_WINDOW,
    Scope, Scopes, Screen, SearchBox, Shell, Sidebar, ToolTipExt, active_theme, fact,
    icons::{Glyph, glyphs},
    paint::hsla,
    theme::{Color, ThemeVariant, keys},
};
use gpui::{
    AnyElement, AnyWindowHandle, App, AsyncApp, ClickEvent, Context, Hsla, Image, IntoElement, ParentElement, Render,
    SharedString, Styled, Task, WeakEntity, Window, div, prelude::*, px, relative,
};
use shellgate_core::{
    Branch, Catalog, Conflict, Entrance, Ide, Item, Kind, Outcome, Script, Settings, Side, Workspace, add_empty,
    cancel_refreshes, distributions, ides, open_in_terminal, remote_url, sync, tree,
};

use crate::{
    agents::Agents,
    branches::Line,
    branches::{Tree, groups},
    category::Removal,
    cleanup::Cleanup,
    details::Diagnosis,
    dock::Dock,
    files::Browser,
    form::Form,
    icons::{self, IconChoice},
    live::{Request, Source},
    many::Many,
    menu::LineMenu,
    motion::{Pane, Wheel, appear, clip},
    ports::Ports,
    project::ProjectView,
    settings::{NewVault, VAULTS},
    tabs::{Part, Tab},
    team::Teams,
    text,
};

const KINDS: [Kind; 8] =
    [Kind::Server, Kind::Container, Kind::Service, Kind::Kubernetes, Kind::Aws, Kind::Shell, Kind::Local, Kind::Other];
const LIST: &str = "list";
const SETTINGS: &str = "settings";
const CLEANUP: &str = "cleanup";
const IDENTITIES: &str = "identities";
const RECENT: usize = 3;
/// With more connections than these, a filter alone does not unfold them all.
const FEW: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    List,
    /// One command on the marked connections.
    Many,
    Identities,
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
    /// Where the settings have a window of their own.
    pub settings_window: Option<AnyWindowHandle>,
    /// The one shown there, among `settings::panes`.
    pub settings_pane: usize,
    pub catalog: Option<Arc<Catalog>>,
    /// Addresses of the repositories of the active workspace.
    pub remotes: Vec<String>,
    pub items: Rc<Vec<Item>>,
    loading: bool,
    pub syncing: bool,
    pub questions: Vec<Question>,
    pub error: Option<SharedString>,
    section: Option<Kind>,
    pub page: Page,
    pub new_vault: NewVault,
    /// See [`Workspace::needs_vault`].
    needs_vault: bool,
    pub teams: Teams,
    pub form: Option<Form>,
    pub diagnosis: Option<Diagnosis>,
    pub deleting: Option<Item>,
    pub removing: Option<Removal>,
    /// The repository of the selected connection.
    pub project: Option<ProjectView>,
    pub ports: Ports,
    /// The icons chosen for the connections, by id.
    pub icons: Rc<HashMap<String, Arc<Image>>>,
    /// The menu of the lines.
    pub menu: LineMenu,
    /// Whether the user asked for something that may give new logos, since the last search.
    pub logos_wanted: bool,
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
    pub cleanup: Cleanup,
    pub agents: Agents,
    pub browser: Browser,
    query: SharedString,
    /// The category chosen in the menu, by id.
    pub dock: Dock,
    pub category: Option<String>,
    pub tree: Tree,
    /// The open systems, and the one that is shown: `None` is the list.
    pub tabs: Vec<Tab>,
    pub tab: Option<String>,
    /// The connection that was selected in the list.
    pub at_home: Option<String>,
    /// The sections of the details that are not as they start.
    folded: HashSet<&'static str>,
    pub selected: Option<String>,
    /// The button that has just copied something, until its timer ends.
    pub copied: Option<(&'static str, Task<()>)>,
    /// The menu of the categories.
    pub pane_open: bool,
    pub pane: Pane,
    wheel: Wheel,
}

impl Hub {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (settings, error) = match Settings::load() {
            Ok(settings) => (settings, None),
            Err(error) => (Settings::default(), Some(error.to_string().into())),
        };
        let mut hub = Self {
            settings,
            settings_window: None,
            settings_pane: 0,
            catalog: None,
            remotes: Vec::new(),
            items: Rc::default(),
            loading: false,
            syncing: false,
            questions: Vec::new(),
            error,
            section: None,
            page: Page::List,
            new_vault: NewVault::default(),
            needs_vault: false,
            teams: Teams::default(),
            form: None,
            diagnosis: None,
            deleting: None,
            removing: None,
            project: None,
            ports: Ports::default(),
            icons: Rc::default(),
            logos_wanted: false,
            menu: LineMenu::default(),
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
            cleanup: Cleanup::default(),
            agents: Agents::default(),
            browser: Browser::default(),
            query: "".into(),
            category: None,
            dock: Dock::new(window, cx),
            tree: Tree::new(cx),
            tabs: Vec::new(),
            tab: None,
            at_home: None,
            folded: HashSet::new(),
            selected: None,
            copied: None,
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
        // An error here comes again below, where it is shown.
        self.needs_vault = Workspace::choose(None, None).is_ok_and(|w| w.needs_vault().unwrap_or(false));
        if self.needs_vault {
            (self.items, self.catalog, self.scripts) = (Rc::default(), None, Vec::new());
            return cx.notify();
        }
        self.loading = true;
        let load = cx.background_spawn(async {
            let workspace = Workspace::choose(None, None).map_err(|e| e.to_string())?;
            // Git takes as long as the vault.
            let (remotes, catalog) = std::thread::scope(|scope| {
                let remotes = scope.spawn(|| workspace.vaults.iter().filter_map(|v| remote_url(v)).collect::<Vec<_>>());
                let catalog = Catalog::load(&workspace);
                (remotes.join().expect("asking Git does not panic"), catalog)
            });
            let catalog = catalog.map_err(|e| e.to_string())?;
            let items = catalog.items();
            let icons = icons::load(&catalog, &items);
            let agents = Agents::load(&catalog, &items)?;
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
                        let known: HashSet<&String> = hub.items.iter().map(|i| &i.id).collect();
                        hub.tree.keep(|id| known.contains(&id.to_string()));
                        hub.keep_tabs(cx);
                        hub.load_project(cx);
                        hub.load_ports();
                        hub.fetch_logos(cx);
                        hub.refresh_old(cx);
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
            let mut has_changed = false;
            for vault in vaults {
                let choices: Vec<_> = answers.iter().filter(|(v, _)| *v == vault).map(|(_, c)| c.clone()).collect();
                match sync(&vault, &choices) {
                    Ok(Outcome::Synced { received, .. }) => has_changed |= received,
                    Ok(Outcome::Conflicts(conflicts)) => {
                        questions.extend(conflicts.into_iter().map(|conflict| Question {
                            vault: vault.clone(),
                            conflict,
                            side: Side::Local,
                        }))
                    }
                    Err(e) => {
                        // It may have received something before.
                        has_changed = true;
                        error = Some(text::sync_error(&e));
                    }
                }
            }
            (questions, error, has_changed)
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let (questions, error, has_changed) = work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.syncing = false;
                hub.questions = questions;
                hub.error = error.or(hub.error.take());
                if has_changed {
                    hub.reload(cx);
                }
                cx.notify();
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
        self.error = None;
        self.launch(item, entrance, cx);
        cx.notify();
    }

    /// Opens a terminal, and keeps the error of those opened before it.
    pub fn launch(&mut self, item: &Item, entrance: &Entrance, cx: &mut Context<Self>) {
        let error = match &item.blocked {
            Some(reason) => Some(text::blocked(reason)),
            None => self.in_terminal(|w, workspace| open_in_terminal(w, workspace, item, entrance), cx),
        };
        self.error = error.or(self.error.take());
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// After the side pane has closed.
    pub fn leave_pane(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.select(self.tab.clone(), cx);
        cx.notify();
    }

    pub fn select(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.pane.keep();
        if self.selected != id {
            (self.selected, self.form, self.diagnosis, self.scale) = (id, None, None, None);
            self.copied = None;
            self.load_project(cx);
            self.load_ports();
        }
    }

    /// Whether the search and the filter want a connection.
    fn is_wanted(&self, item: &Item, query: &str) -> bool {
        self.section.is_none_or(|s| s == item.kind)
            && self.is_in_category(item)
            && [&item.name, &item.group, &item.detail]
                .into_iter()
                .chain(&item.tags)
                .chain(&item.public_ip)
                .chain(&item.site)
                .chain(&item.notes)
                .any(|t| t.to_lowercase().contains(query))
    }

    /// The categories of the vault, then the pages about it.
    fn sidebar(&self, cx: &mut Context<Self>) -> Sidebar {
        let mut categories = tree(&self.items, |_| true);
        add_empty(&mut categories, &self.catalog.as_ref().map(|c| c.category_places()).unwrap_or_default());
        let place = |key: &'static str, label, icon| Place { key: key.into(), label, icon, inside: Vec::new() };
        let catalog = self.catalog.as_deref();
        let all = place(LIST, tr!("All connections"), glyphs::HOME);
        let (select, button, pane) = (cx.entity(), cx.entity(), cx.entity());
        Sidebar {
            places: std::iter::once(all).chain(categories.iter().map(|b| category_place(catalog, b))).collect(),
            pages: [
                place(IDENTITIES, tr!("Identities"), glyphs::CONTACT),
                place(CLEANUP, tr!("Clean up vault"), glyphs::BROOM),
            ]
            .into_iter()
            .chain((!SETTINGS_WINDOW).then(|| place(SETTINGS, tr!("Settings"), glyphs::SETTINGS)))
            .collect(),
            selected: match self.page {
                Page::Settings => SETTINGS.into(),
                Page::Identities => IDENTITIES.into(),
                Page::Cleanup => CLEANUP.into(),
                Page::List | Page::Many => self.category.clone().map_or(LIST.into(), Into::into),
            },
            on_select: Rc::new(move |key, _, cx| {
                select.update(cx, |hub, cx| {
                    hub.page = match key.as_ref() {
                        SETTINGS => Page::Settings,
                        IDENTITIES => Page::Identities,
                        CLEANUP => Page::Cleanup,
                        key => {
                            hub.category = (key != LIST).then(|| key.to_string());
                            Page::List
                        }
                    };
                    if hub.page == Page::Cleanup {
                        hub.search_stale(cx);
                    }
                    hub.select(None, cx);
                    cx.notify();
                })
            }),
            is_here: self.tab.is_none(),
            is_open: self.pane_open,
            on_button: Rc::new(move |(), _, cx| button.update(cx, |hub, cx| hub.toggle_menu(cx))),
            on_open_change: Rc::new(move |open, _, cx| {
                pane.update(cx, |hub, cx| {
                    hub.pane_open = open;
                    cx.notify();
                })
            }),
        }
    }

    fn list(&self, colors: Colors, window: &mut Window, cx: &mut Context<Self>) -> Screen {
        let query = self.query.to_lowercase();
        let groups = groups(tree(&self.items, |i| self.is_wanted(i, &query)));
        let recent = self.recent();
        let has_vaults = !self.settings.active().vaults.is_empty();
        let mut actions = div().flex().items_center().gap(px(4.0));
        if self.syncing {
            actions = actions
                .child(ProgressRing::new("syncing"))
                .child(div().px(px(4.0)).text_color(colors.secondary).child(tr!("Syncing")));
        }
        // In the general list it would question every system at once.
        let sources = if self.section.is_some() { self.sources(self.section) } else { Vec::new() };
        if !sources.is_empty() {
            let refreshing = self.is_refreshing(&sources);
            let asked = sources.clone();
            actions = actions
                .children(refreshing.then(|| ProgressRing::new("refreshing")))
                .child(div().text_size(crate::ui::SMALL).text_color(colors.secondary).child(self.freshness(&sources)))
                .children(refreshing.then(|| {
                    Button::new("cancel-refresh").content(tr!("Cancel")).on_click(|_, _, _| cancel_refreshes())
                }))
                .children((!refreshing).then(|| {
                    Button::new("refresh")
                        .content(tr!("Refresh"))
                        .on_click(cx.listener(move |hub, _, _, cx| hub.refresh(asked.clone(), cx)))
                        .tool_tip("refresh-tip", tr!("Ask again which systems there are and their state"))
                }));
        }
        if has_vaults {
            actions = actions.child(icon_button("new", glyphs::ADD, tr!("New SSH connection")).on_click(cx.listener(
                |hub, _, _, cx| {
                    hub.select(None, cx);
                    hub.form = hub.catalog.as_ref().and_then(|c| Form::new(c, hub.shown_category()));
                    cx.notify();
                },
            )));
            actions = actions.children(self.category_buttons(cx));
        }
        let (glyph, label) = if !self.remotes.is_empty() {
            (glyphs::SYNC, tr!("Sync the vaults: send and receive the changes"))
        } else {
            (glyphs::REFRESH, tr!("Reload the vault"))
        };
        actions = actions.child(icon_button("reload", glyph, label).disabled(self.syncing).on_click(cx.listener(
            |hub, _, _, cx| {
                hub.error = None;
                hub.reload(cx);
                hub.sync(cx);
            },
        )));
        let title = match &self.category {
            Some(id) => self.category_name(id),
            None => tr!("Connections"),
        };
        let icon = self.shown_category().and_then(|id| self.icons.get(id)).cloned();
        let header = Header {
            picture: icon.map(|icon| -> Picture { Box::new(move |size| logo(&icon, size).into_any_element()) }),
            title,
            actions: vec![actions.into_any_element()],
            ..Default::default()
        };
        let (search, scopes) = (self.search_box(cx), self.scopes(colors, cx));
        let screen = |content: gpui::Div| Screen {
            id: format!("list/{:?}", self.category).into(),
            header: Some(header),
            search: Some(search),
            scopes: Some(scopes),
            body: Body::Document {
                id: "list",
                content: content.into_any_element(),
                scroll: Some(self.tree.scroll.clone()),
                max_width: None,
            },
        };
        // The bar of the marked connections may be over the last ones.
        let mut page = column().pb(px(72.0));
        // The form shows its own errors.
        if self.form.is_none() {
            page = page.children(self.error_bar(cx));
        }
        page = page.children(self.refresh_errors(&sources));
        let is_chosen = self.catalog.as_ref().is_some_and(|c| c.workspace().only.is_none());
        if !has_vaults && is_chosen {
            let hub = cx.entity();
            let connect = move |_: &mut Window, cx: &mut App| {
                hub.update(cx, |hub, cx| {
                    hub.settings_pane = VAULTS;
                    hub.open_settings(cx);
                });
            };
            page = page.child(
                InfoBar::new("read-only")
                    .severity(InfoBarSeverity::Informational)
                    .title(tr!("Read-only vault"))
                    .message(tr!("To change the connections, the categories and the services, add its git repository."))
                    .action(tr!("Open the settings"), connect),
            );
        }
        let unreadable = self.catalog.as_ref().map_or(0, |c| c.unreadable());
        if unreadable > 0 {
            page = page.child(
                InfoBar::new("unreadable")
                    .severity(InfoBarSeverity::Warning)
                    .title(tr!("Unreadable entries: %{count}", count = unreadable))
                    .message(tr!("They belong to another user or role of the vault, or they are damaged.")),
            );
        }
        if self.loading && self.items.is_empty() {
            return screen(
                page.child(div().flex().justify_center().p(px(48.0)).child(ProgressRing::new("loading").size(32.0))),
            );
        }
        page = page.children(self.open_tunnels(colors, cx));
        if !recent.is_empty() {
            let shown = recent.iter().map(|i| i.id.as_str()).collect::<Vec<_>>().join("/");
            let cards = recent.into_iter().enumerate().map(|(i, item)| self.recent_card(i, item, colors, cx));
            let cards = div().flex().gap(px(8.0)).pb(px(12.0)).children(cards);
            page = page
                .child(div().text_color(colors.secondary).child(tr!("Recent")))
                .child(appear(format!("recent/{shown}"), cards));
        }
        if groups.is_empty() && self.error.is_none() {
            page = page.child(div().text_color(colors.secondary).child(tr!("No connection matches the search.")));
        }
        let found = groups.iter().map(|g| g.count).sum::<usize>();
        let is_open = !query.is_empty() || (self.section.is_some() && found <= FEW);
        let filter = format!("{:?}/{}", self.section, query.is_empty());
        screen(page.child(self.branches(groups, &filter, is_open, colors, window, cx)))
    }

    fn category_name(&self, id: &str) -> SharedString {
        let spots = self.items.iter().flat_map(|i| &i.place);
        let name = spots.into_iter().find(|s| s.id == id).map(|s| s.name.clone());
        // One without connections is only in the vault.
        let empty = || Some(self.catalog.as_ref()?.category_draft(self.shown_category()?)?.name);
        let name = name.or_else(empty).unwrap_or_default();
        if name.is_empty() { tr!("No group") } else { name.into() }
    }

    fn search_box(&self, cx: &mut Context<Self>) -> SearchBox {
        let hub = cx.entity();
        SearchBox::new("search")
            .text(self.query.clone())
            .placeholder(tr!("Search by name, host, group or tag"))
            .accessibility_label(tr!("Search connections"))
            .on_text_changed(move |text, _, cx| {
                hub.update(cx, |hub, cx| {
                    hub.query = text;
                    cx.notify();
                })
            })
    }

    /// Marks every connection that is shown, or in what is shown closed.
    pub fn mark_all(&mut self, cx: &mut Context<Self>) {
        let query = self.query.to_lowercase();
        let wanted = |i: &&Item| match &self.tab {
            Some(tab) => i.place.iter().any(|s| s.id == *tab),
            None => self.is_wanted(i, &query),
        };
        self.tree.marked = self.items.iter().filter(wanted).map(|i| i.id.clone()).collect();
        cx.notify();
    }

    /// The kinds of connection there are, to show one at a time.
    fn scopes(&self, colors: Colors, cx: &mut Context<Self>) -> Scopes {
        let (mut shown, mut choices) = (vec![None], Vec::new());
        let total = self.items.iter().filter(|i| self.is_in_category(i)).count();
        choices.push(Scope { label: tr!("All"), icon: glyphs::ALL_APPS, tint: None, count: total });
        for kind in KINDS {
            let count = self.items.iter().filter(|i| i.kind == kind && self.is_in_category(i)).count();
            if count > 0 {
                let tint = Some(tint(kind, colors));
                choices.push(Scope { label: text::kind(kind), icon: glyph(kind), tint, count });
                shown.push(Some(kind));
            }
        }
        let (hub, selected) = (cx.entity(), shown.iter().position(|kind| *kind == self.section).unwrap_or(0));
        Scopes::new("scopes").choices(choices).selected(selected).on_change(move |index, _, cx| {
            hub.update(cx, |hub, cx| {
                hub.section = shown.get(index).copied().flatten();
                hub.tree.rearrange();
                cx.notify();
            })
        })
    }

    fn is_in_category(&self, item: &Item) -> bool {
        self.category.as_ref().is_none_or(|id| item.place.iter().any(|s| s.id == *id))
    }

    pub fn error_bar(&self, cx: &mut Context<Self>) -> Option<InfoBar> {
        let hub = cx.entity();
        self.error.as_ref().map(|error| {
            InfoBar::new("error")
                .severity(InfoBarSeverity::Error)
                .title(tr!("Something went wrong"))
                .message(error.clone())
                .on_close(move |_, cx| {
                    hub.update(cx, |hub, cx| {
                        hub.error = None;
                        cx.notify();
                    })
                })
        })
    }

    fn recent(&self) -> Vec<Item> {
        if !self.query.is_empty() {
            return Vec::new();
        }
        let is_shown = |i: &&Item| i.last_used.is_some() && i.blocked.is_none() && self.is_wanted(i, "");
        let mut used: Vec<&Item> = self.items.iter().filter(is_shown).collect();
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
            .child(picture(&self.icons, &item, 28.0, colors))
            .child(two_lines(item.name.clone(), format!("{} · {}", item.group, used(&item)), colors));
        let chosen = item.clone();
        let open_tab = cx.listener(move |hub, event: &ClickEvent, _, cx| {
            if event.is_middle_click() {
                hub.open_tab(&chosen, Part::Overview, cx);
            }
        });
        let card = div().id(("recent-card", index)).on_aux_click(open_tab).flex_1().min_w(px(0.0));
        self.with_menu(card, Line::of(item.clone()), cx).child(
            Button::new(("recent", index))
                .stretch(true)
                .accessibility_label(tr!("Open %{name}", name = item.name))
                .content(content.into_any_element())
                .on_click(cx.listener(move |hub, _, _, cx| hub.open(&item, &Entrance::default(), cx))),
        )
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
        let content = expanded.then(|| content.into_any_element());
        Expander::new(id).header(title).expanded(expanded).content(content).on_expanded_change(move |_, _, cx| {
            hub.update(cx, |hub, cx| {
                if !hub.folded.remove(id) {
                    hub.folded.insert(id);
                }
                cx.notify();
            })
        })
    }
}

impl Render for Hub {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Colors::of(cx);
        let docked = self.dock_page(cx).map(|d| Screen {
            id: "tab".into(),
            header: None,
            search: None,
            scopes: None,
            body: Body::Whole(d),
        });
        let is_docked = docked.is_some();
        let screen = match (docked.or_else(|| self.tab_page(colors, window, cx)), self.page) {
            (Some(screen), _) => screen,
            (None, Page::Settings) => self.settings_page(colors, cx),
            (None, Page::Identities) => self.identities_page(colors, cx),
            (None, Page::Cleanup) => self.cleanup_page(colors, cx),
            (None, Page::Many) => self.many_page(colors, cx),
            (None, Page::List) if self.needs_vault => self.welcome_page(cx),
            (None, Page::List) => self.list(colors, window, cx),
        };
        let has_marks = !is_docked && (self.tab.is_some() || self.page == Page::List);
        let bar = has_marks.then(|| self.bulk_bar(colors, cx)).flatten();
        let side = (has_marks && bar.is_none() || self.form.is_some()).then(|| self.side_pane(colors, cx)).flatten();
        let width = self.pane.width(side.is_some(), window, cx);
        let shell = Shell {
            sidebar: self.sidebar(cx),
            tabs: self.strip(colors, cx),
            screen,
            floating: bar.map(IntoElement::into_any_element),
            side: side.map(|side| clip(width, side).into_any_element()),
        };
        div()
            .size_full()
            .text_size(crate::ui::TEXT)
            .text_color(colors.primary)
            .on_key_down(cx.listener(|hub, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                // Not a form, which may have something written in it.
                if !hub.tree.marked.is_empty() {
                    hub.tree.marked.clear();
                    cx.notify();
                } else if hub.selected != hub.tab && hub.form.is_none() {
                    hub.close_pane(cx);
                }
            }))
            .child(self.wheel.layer())
            .child(shell)
            .children(self.dialogs(colors, cx))
    }
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub primary: Hsla,
    pub secondary: Hsla,
    pub stroke: Hsla,
    pub card: Hsla,
    /// For what covers something else.
    pub solid: Hsla,
    /// Under the mouse, or selected.
    pub hover: Hsla,
    pub accent: Hsla,
    pub is_dark: bool,
    pub success: Color,
    pub critical: Color,
}

impl Colors {
    pub fn of(cx: &App) -> Self {
        let theme = active_theme(cx);
        Self {
            primary: hsla(theme.color(keys::TEXT_FILL_COLOR_PRIMARY)),
            secondary: hsla(theme.color(keys::TEXT_FILL_COLOR_SECONDARY)),
            stroke: crate::ui::hairline(cx),
            solid: hsla(theme.color(keys::SOLID_BACKGROUND_FILL_COLOR_QUARTERNARY)),
            card: hsla(theme.color(keys::CARD_BACKGROUND_FILL_COLOR_DEFAULT)),
            hover: hsla(theme.color(keys::SUBTLE_FILL_COLOR_SECONDARY)),
            accent: hsla(theme.color(keys::ACCENT_TEXT_FILL_COLOR_PRIMARY_BRUSH)),
            is_dark: theme.variant() == ThemeVariant::Dark,
            success: theme.color(keys::SYSTEM_FILL_COLOR_SUCCESS),
            critical: theme.color(keys::SYSTEM_FILL_COLOR_CRITICAL),
        }
    }
}

/// A category in the menu, with those in it.
fn category_place(catalog: Option<&Catalog>, branch: &Branch) -> Place {
    let is_shared = catalog.is_some_and(|c| c.is_of_team(&branch.spot.id));
    Place {
        key: branch.spot.id.clone().into(),
        label: if branch.spot.name.is_empty() { tr!("No group") } else { branch.spot.name.clone().into() },
        icon: if is_shared { glyphs::PEOPLE } else { glyphs::FOLDER },
        inside: branch.children.iter().filter(|b| b.spot.kind.is_none()).map(|b| category_place(catalog, b)).collect(),
    }
}

/// How many there are of something.
pub fn total(count: usize) -> gpui::Div {
    // Dimmed, not coloured: it must also hold on the accent colour.
    div().opacity(0.7).font_weight(gpui::FontWeight::NORMAL).child(count.to_string())
}

/// What goes in a page, one below the other.
pub fn column() -> gpui::Div {
    div().w_full().flex().flex_col().gap(px(8.0))
}

/// A page that scrolls.
pub fn document(id: &'static str, max_width: Option<f32>, header: Header, content: gpui::Div) -> Screen {
    let body = Body::Document { id, content: content.into_any_element(), scroll: None, max_width };
    Screen { id: id.into(), header: Some(header), search: None, scopes: None, body }
}

/// A button with only an icon, which its tooltip explains.
#[derive(IntoElement)]
pub struct IconButton {
    id: &'static str,
    label: SharedString,
    button: Button,
}

pub fn icon_button(id: &'static str, glyph: Glyph, label: SharedString) -> IconButton {
    let icon = FontIcon::new(glyph).font_size(16.0).into_any_element();
    let button = Button::new(id).subtle().accessibility_label(label.clone()).content(icon);
    IconButton { id, label, button }
}

impl IconButton {
    pub fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.button = self.button.tab_stop(tab_stop);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.button = self.button.disabled(disabled);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.button = self.button.on_click(handler);
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.button.tool_tip((self.id, 1usize), self.label).below()
    }
}

pub fn production(colors: Colors) -> gpui::Div {
    div()
        .flex_none()
        .px(px(8.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(hsla(colors.critical))
        .bg(hsla(colors.critical.with_opacity(0.14)))
        .text_color(hsla(colors.critical))
        .text_size(crate::ui::SMALL)
        .child(tr!("Production"))
}

pub fn two_lines(first: impl Into<SharedString>, second: impl Into<SharedString>, colors: Colors) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.0))
        .line_height(relative(1.4))
        .child(div().truncate().child(first.into()))
        .child(div().truncate().text_size(crate::ui::SMALL).text_color(colors.secondary).child(second.into()))
}

pub fn field(label: SharedString, value: &str, colors: Colors) -> Option<gpui::Div> {
    (!value.is_empty()).then(|| fact(label, value.to_string(), colors))
}

pub fn used(item: &Item) -> SharedString {
    item.last_used.map(|t| text::ago(now().saturating_sub(t))).unwrap_or_default()
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The icon chosen for a connection, or the one of its kind.
pub fn picture(icons: &HashMap<String, Arc<Image>>, item: &Item, size: f32, colors: Colors) -> AnyElement {
    match icons.get(&item.id) {
        Some(icon) => logo(icon, size).into_any_element(),
        None => tile(item.kind, size, colors).into_any_element(),
    }
}

pub fn logo(icon: &Arc<Image>, size: f32) -> gpui::Div {
    // Most logos are made for a light page: on a dark one some would disappear.
    let frame = div().size(px(size)).flex_none().p(px(size * 0.1)).rounded(px(size * 0.2)).bg(gpui::white());
    frame.child(gpui::img(icon.clone()).size_full())
}

/// The icon of a kind, on its colour.
pub fn tile(kind: Kind, size: f32, colors: Colors) -> gpui::Div {
    let tint = tint(kind, colors);
    // Too small for a frame.
    let (icon, back) = if size < 20.0 { (size, 0.0) } else { (size * 0.57, 0.16) };
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.2))
        .bg(hsla(tint.with_opacity(back)))
        .child(FontIcon::new(glyph(kind)).font_size(icon).foreground(tint))
}

/// The colour of a kind of connection.
pub fn tint(kind: Kind, colors: Colors) -> Color {
    let (dark, light) = match kind {
        Kind::Server => (0xFF60CDFF, 0xFF005FB8),
        Kind::Container => (0xFF4FD1C5, 0xFF0B7A75),
        Kind::Service => (0xFFC79BFF, 0xFF7A3EC2),
        Kind::Kubernetes => (0xFF8FA8FF, 0xFF3A5BD0),
        Kind::Aws => (0xFFFFB35C, 0xFFB35900),
        Kind::Shell => (0xFF7BD66F, 0xFF2E7D32),
        Kind::Local => (0xFFA9BCD0, 0xFF4A6078),
        Kind::Other => (0xFFB8B8B8, 0xFF5F5F5F),
    };
    Color::from_argb(if colors.is_dark { dark } else { light })
}

/// A tag of a connection.
pub fn tag(text: &str, colors: Colors) -> gpui::Div {
    div()
        .flex_none()
        .px(px(8.0))
        .rounded(px(10.0))
        .bg(colors.accent.opacity(0.14))
        .text_color(colors.accent)
        .text_size(crate::ui::SMALL)
        .child(text.to_string())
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

/// The whole window, with a vault of its own. Only macOS has `test-support`.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};
    #[cfg(not(feature = "winui"))]
    use gpui::{Modifiers, point};
    use shellgate_core::{CategoryDraft, Draft, LoginDraft, SshDraft};

    use super::*;
    use crate::form::Form;

    const ISOLATED: &str = "SHELLGATE_TEST_HOME";

    /// Whether the test can go on. The window reads and synchronizes the vaults of the user, so the test `name` runs
    /// again in a process with another home folder: changing the variable here would change it for the other tests too.
    fn is_isolated(name: &str) -> bool {
        if std::env::var_os(ISOLATED).is_some() {
            return true;
        }
        let home = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("hub::tests::{name}"), "--nocapture"])
            .env("HOME", home.path())
            .env(ISOLATED, "1")
            .env_remove("SHELLGATE_VAULT")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        // A wrong name runs nothing, and that is a success too.
        let has_run = output.status.success() && text.contains("1 passed");
        assert!(has_run, "{text}\n{}", String::from_utf8_lossy(&output.stderr));
        false
    }

    fn window(cx: &mut TestAppContext) -> (Entity<Hub>, &mut VisualTestContext) {
        cx.update(crate::prepare);
        let mut hub = None;
        let window = cx.add_window(|window, cx| {
            let view = cx.new(|cx| Hub::new(window, cx));
            hub = Some(view.clone());
            gpui_component::Root::new(view, window, cx)
        });
        let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
        cx.run_until_parked();
        (hub.unwrap(), cx)
    }

    /// Changes the window, then draws it and waits for what it started.
    fn act<T>(
        hub: &Entity<Hub>,
        cx: &mut VisualTestContext,
        change: impl FnOnce(&mut Hub, &mut Context<Hub>) -> T,
    ) -> T {
        let result = hub.update(cx, |hub, cx| {
            cx.notify();
            change(hub, cx)
        });
        cx.run_until_parked();
        result
    }

    fn with_vault() {
        let mut settings = Settings::default();
        settings.create_vault("Work").unwrap();
        settings.save().unwrap();
        let catalog = Catalog::load(&Workspace::choose(None, None).unwrap()).unwrap();
        for (name, tags) in [("Box", vec![]), ("Web", vec!["prod".to_string()])] {
            catalog.save(None, &draft(&catalog, name, tags)).unwrap();
        }
    }

    fn draft(catalog: &Catalog, name: &str, tags: Vec<String>) -> Draft {
        let host = Some(format!("{}.example", name.trim().to_lowercase()));
        let ssh = SshDraft { host, port: 22, gateway: None, login: LoginDraft::User("me".into()) };
        let category = catalog.new_category().unwrap();
        Draft { name: name.into(), tags, category, ssh: Some(ssh), ..Default::default() }
    }

    fn names(hub: &Hub) -> Vec<&str> {
        let mut names: Vec<&str> = hub.items.iter().map(|i| i.name.as_str()).collect();
        names.sort();
        names
    }

    #[gpui::test]
    fn the_first_start_asks_for_a_vault(cx: &mut TestAppContext) {
        if !is_isolated("the_first_start_asks_for_a_vault") {
            return;
        }
        let (hub, cx) = window(cx);
        hub.read_with(cx, |hub, _| assert!(hub.needs_vault && hub.catalog.is_none() && hub.error.is_none()));
        with_vault();
        act(&hub, cx, |hub, cx| {
            hub.settings = Settings::load().unwrap();
            hub.reload(cx);
        });
        hub.read_with(cx, |hub, _| {
            assert!(!hub.needs_vault && !hub.loading && hub.error.is_none(), "{:?}", hub.error);
            assert_eq!(names(hub), ["Box", "Web"]);
        });
    }

    #[gpui::test]
    fn every_page_can_be_drawn(cx: &mut TestAppContext) {
        if !is_isolated("every_page_can_be_drawn") {
            return;
        }
        with_vault();
        let (hub, cx) = window(cx);
        for language in ["en", "it"] {
            rust_i18n::set_locale(language);
            for page in [Page::List, Page::Many, Page::Identities, Page::Cleanup, Page::Settings] {
                act(&hub, cx, |hub, _| hub.page = page);
            }
            act(&hub, cx, |hub, _| hub.page = Page::List);
            let item = hub.read_with(cx, |hub, _| hub.items[0].clone());
            for part in [Part::Overview, Part::Inside, Part::Ports] {
                act(&hub, cx, |hub, cx| hub.open_tab(&item, part, cx));
            }
            hub.read_with(cx, |hub, _| assert_eq!((hub.tabs.len(), &hub.tab), (1, &Some(item.id.clone()))));
            act(&hub, cx, |hub, cx| hub.enter_tab(None, None, cx));
            act(&hub, cx, |hub, cx| hub.select(Some(item.id.clone()), cx));
            act(&hub, cx, |hub, _| hub.form = Form::edit(hub.catalog.as_ref().unwrap(), &item.id));
            act(&hub, cx, |hub, cx| hub.leave_pane(cx));
        }
        hub.read_with(cx, |hub, _| assert_eq!(hub.error, None));
    }

    /// With the components of Windows the sidebar is elsewhere.
    #[cfg(not(feature = "winui"))]
    #[gpui::test]
    fn mouse_and_keyboard_reach_the_page(cx: &mut TestAppContext) {
        if !is_isolated("mouse_and_keyboard_reach_the_page") {
            return;
        }
        with_vault();
        let (hub, cx) = window(cx);
        act(&hub, cx, |hub, _| hub.page = Page::Identities);
        // The first place of the sidebar: all the connections.
        cx.simulate_click(point(px(60.0), px(84.0)), Modifiers::default());
        hub.read_with(cx, |hub, _| assert_eq!((hub.page, &hub.category), (Page::List, &None)));

        act(&hub, cx, |hub, cx| {
            hub.query = "PROD".into();
            hub.mark_all(cx);
        });
        hub.read_with(cx, |hub, _| {
            let marked = hub.items.iter().filter(|i| hub.tree.marked.contains(&i.id));
            assert_eq!(marked.map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Web"]);
        });
        cx.simulate_keystrokes("escape");
        hub.read_with(cx, |hub, _| assert!(hub.tree.marked.is_empty()));
    }

    #[gpui::test]
    fn a_change_is_shown_and_a_wrong_one_keeps_the_form(cx: &mut TestAppContext) {
        if !is_isolated("a_change_is_shown_and_a_wrong_one_keeps_the_form") {
            return;
        }
        with_vault();
        let (hub, cx) = window(cx);
        let save = |name: &'static str| {
            move |hub: &mut Hub, cx: &mut Context<Hub>| {
                hub.form = Form::new(hub.catalog.as_ref().unwrap(), None);
                assert!(hub.form.is_some());
                hub.change(|c| c.save(None, &draft(c, name, vec![])).map(Some), text::edit_error, cx);
            }
        };
        act(&hub, cx, save(" "));
        hub.read_with(cx, |hub, _| assert!(hub.form.is_some() && hub.error.is_some() && hub.items.len() == 2));
        act(&hub, cx, save("New"));
        hub.read_with(cx, |hub, _| {
            assert!(hub.form.is_none() && hub.error.is_none(), "{:?}", hub.error);
            assert_eq!(names(hub), ["Box", "New", "Web"]);
            let selected = hub.items.iter().find(|i| Some(&i.id) == hub.selected.as_ref());
            assert_eq!(selected.map(|i| i.name.as_str()), Some("New"));
        });

        // The tab of what is deleted closes.
        let new = hub.read_with(cx, |hub, _| hub.items.iter().find(|i| i.name == "New").unwrap().clone());
        act(&hub, cx, |hub, cx| hub.open_tab(&new, Part::Ports, cx));
        act(&hub, cx, |hub, cx| hub.change(move |c| c.delete(&new.id).map(|()| None), text::edit_error, cx));
        hub.read_with(cx, |hub, _| {
            assert_eq!((names(hub), hub.tabs.len(), &hub.tab), (vec!["Box", "Web"], 0, &None));
        });

        let category = CategoryDraft { name: "Empty".into(), parent: None, identity: None };
        act(&hub, cx, |hub, cx| {
            hub.change(move |c| c.save_category(None, &category).map(|_| None), text::edit_error, cx);
        });
        let places = hub.update(cx, |hub, cx| hub.sidebar(cx).places);
        assert!(places.iter().any(|p| p.label == "Empty" || p.inside.iter().any(|i| i.label == "Empty")));
    }
}
