//! Ports of the selected connection, and the tunnels that are open.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    time::Duration,
};

use gpui::{
    AsyncApp, ClipboardItem, Context, IntoElement, ParentElement, SharedString, Styled, WeakEntity, div, prelude::*, px,
};
use gpui_winui::{
    Button, FontIcon, ProgressRing, TextBox,
    icons::{Glyph, glyphs},
    paint::hsla,
};
use shellgate_core::{
    Entrance, Item, Kind, Named, PortService, Protocol, ServiceDraft, Tunnel, declared_ports, page, web_page,
};

use crate::{
    category::Removal,
    form::Form,
    hub::{Colors, Hub, logo, two_lines},
    services::ServiceForm,
    text,
};

/// How often to look for tunnels that ended by themselves.
const POLL: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Ports {
    pub tunnels: Vec<Open>,
    opening: HashSet<(String, u16)>,
    /// The connection that the fields below are about.
    id: String,
    /// The ports that the container declares. `None` before asking.
    declared: Option<BTreeSet<u16>>,
    asking: bool,
    typed: String,
    error: Option<SharedString>,
}

pub struct Open {
    id: String,
    name: String,
    port: u16,
    tunnel: Tunnel,
}

impl Ports {
    /// The open ports of a connection, each with the one of this PC.
    pub fn of(&self, id: &str) -> impl Iterator<Item = (u16, u16)> {
        self.tunnels.iter().filter(move |t| t.id == id).map(|t| (t.port, t.tunnel.local))
    }
}

/// Opens the site on a port, if there is one: databases and other services have none.
///
/// Never the path that a service says: it comes from the vault, and here nobody has seen it.
fn browse(port: u16, local: u16, cx: &mut Context<Hub>) {
    let work = cx.background_spawn(async move { web_page(port, local) });
    cx.spawn(async move |_, cx: &mut AsyncApp| {
        if let Some(page) = work.await {
            cx.update(|cx| cx.open_url(&page));
        }
    })
    .detach();
}

impl Hub {
    /// Forgets what was about another connection.
    pub fn load_ports(&mut self) {
        let id = self.selected.clone().unwrap_or_default();
        if self.ports.id != id {
            let ports = std::mem::take(&mut self.ports);
            self.ports = Ports { id, tunnels: ports.tunnels, opening: ports.opening, ..Default::default() };
        }
    }

    fn open_port(&mut self, port: u16, browsing: bool, cx: &mut Context<Self>) {
        let Some(item) = self.items.iter().find(|i| i.id == self.ports.id).cloned() else { return };
        let Some(catalog) = self.catalog.clone() else { return };
        let key = (item.id.clone(), port);
        let open = self.ports.of(&item.id).find(|(p, _)| *p == port);
        if let Some((_, local)) = open.filter(|_| browsing) {
            browse(port, local, cx);
        }
        if open.is_some() || !self.ports.opening.insert(key.clone()) {
            return;
        }
        self.ports.error = None;
        let id = item.id.clone();
        let work = cx.background_spawn(async move { Tunnel::open(&catalog, &id, port, None) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.ports.opening.remove(&key);
                match result {
                    Ok(tunnel) => {
                        if browsing {
                            browse(port, tunnel.local, cx);
                        }
                        hub.ports.tunnels.push(Open { id: item.id, name: item.name, port, tunnel });
                        if hub.ports.tunnels.len() == 1 {
                            Self::watch_tunnels(cx);
                        }
                    }
                    Err(error) => hub.port_error(&item.id, &item.name, text::tunnel_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens what is needed to work on a connection: the terminal, its saved ports with their sites, and the clone.
    pub fn open_environment(&mut self, item: &Item, cx: &mut Context<Self>) {
        self.open(item, &Entrance::default(), cx);
        for port in self.catalog.as_ref().map(|c| c.ports(&item.id)).unwrap_or_default() {
            self.open_port(port.number, true, cx);
        }
        self.open_in_last_ide(cx);
    }

    /// Only when there is more to open than the terminal.
    pub fn environment_button(&self, item: &Item, cx: &mut Context<Self>) -> Option<Button> {
        let has_ports = self.catalog.as_ref().is_some_and(|c| !c.ports(&item.id).is_empty());
        let item = item.clone();
        (item.blocked.is_none() && (has_ports || self.has_clone(&item.id))).then(|| {
            Button::new("environment")
                .content(tr!("Open environment"))
                .on_click(cx.listener(move |hub, _, _, cx| hub.open_environment(&item, cx)))
        })
    }

    /// Shows the error next to the ports, or at the top if the user has moved to another connection.
    fn port_error(&mut self, id: &str, name: &str, error: SharedString) {
        match self.ports.id == id {
            true => self.ports.error = Some(error),
            false => self.error = Some(format!("{name}: {error}").into()),
        }
    }

    /// Removes the tunnels that ended by themselves, until none is left.
    fn watch_tunnels(cx: &mut Context<Self>) {
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(POLL).await;
                let left = hub.update(cx, |hub, cx| {
                    for ended in hub.ports.tunnels.extract_if(.., |t| !t.tunnel.is_open()).collect::<Vec<_>>() {
                        let error = tr!("The connection to port %{port} ended.", port = ended.port);
                        hub.port_error(&ended.id, &ended.name, error);
                        cx.notify();
                    }
                    hub.ports.tunnels.len()
                });
                if !left.is_ok_and(|left| left > 0) {
                    return;
                }
            }
        })
        .detach();
    }

    fn close_port(&mut self, id: &str, port: u16, cx: &mut Context<Self>) {
        let closed: Vec<Open> = self.ports.tunnels.extract_if(.., |t| t.id == id && t.port == port).collect();
        // It waits for the process to end.
        cx.background_spawn(async move { drop(closed) }).detach();
        cx.notify();
    }

    fn keep_port(&mut self, port: u16, keep: bool, cx: &mut Context<Self>) {
        let id = self.ports.id.clone();
        let work = move |catalog: &shellgate_core::Catalog| catalog.save_port(&id, port, keep).map(|()| Some(id));
        self.change(work, text::edit_error, cx);
    }

    fn ask_ports(&mut self, cx: &mut Context<Self>) {
        let Some(catalog) = self.catalog.clone() else { return };
        (self.ports.asking, self.ports.error) = (true, None);
        let id = self.ports.id.clone();
        let asked = id.clone();
        let work = cx.background_spawn(async move { declared_ports(&catalog, &asked) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                if hub.ports.id != id {
                    return;
                }
                hub.ports.asking = false;
                match result {
                    Ok(ports) => hub.ports.declared = Some(ports),
                    Err(error) => hub.ports.error = Some(text::tunnel_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn ports_section(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let catalog = self.catalog.as_ref()?;
        let state = &self.ports;
        if item.blocked.is_some() || matches!(item.kind, Kind::Local) || state.id != item.id {
            return None;
        }
        let small = |text: SharedString| div().text_size(px(12.0)).text_color(colors.secondary).child(text);
        let typed = || (SharedString::default(), Some(false));
        // Whether the user keeps the port. The services have rows of their own.
        let mut rows: BTreeMap<u16, (SharedString, Option<bool>)> = BTreeMap::new();
        for port in state.declared.iter().flatten() {
            rows.insert(*port, (tr!("Declared by the container"), Some(false)));
        }
        for tunnel in state.tunnels.iter().filter(|t| t.id == item.id) {
            rows.entry(tunnel.port).or_insert_with(typed);
        }
        for (_, port) in state.opening.iter().filter(|(id, _)| *id == item.id) {
            rows.entry(*port).or_insert_with(typed);
        }
        for port in catalog.ports(&item.id) {
            match port.service {
                Some(_) => drop(rows.remove(&port.number)),
                None => drop(rows.insert(port.number, (tr!("Saved"), Some(true)))),
            }
        }
        let services = catalog.services(&item.id).into_iter().map(|s| {
            let scheme = match s.draft.protocol {
                Protocol::Http => " · HTTP",
                Protocol::Https => " · HTTPS",
                Protocol::None | Protocol::Custom => "",
            };
            let about = format!("{}{scheme}", tr!("Port %{port}", port = s.draft.port));
            (s.draft.port, s.draft.name.clone(), about.into(), None, Some(s))
        });
        let ports = rows.into_iter().map(|(port, (about, is_saved))| (port, port.to_string(), about, is_saved, None));
        let mut section = div().flex().flex_col().gap(px(8.0));
        for (index, (port, name, source, is_saved, service)) in services.chain(ports).enumerate() {
            let open = state.tunnels.iter().find(|t| t.id == item.id && t.port == port);
            let status = open.map_or(source, |t| address(t, service.as_ref().map(|s| &s.draft)).into());
            let icon = service.as_ref().and_then(|s| self.icons.get(&s.id)).map(|icon| logo(icon, 28.0).mr(px(4.0)));
            let mut row = div().flex().items_center().gap(px(4.0)).children(icon);
            row = row.child(two_lines(name, status, colors).flex_1());
            row = match open {
                Some(open) => row.children(self.tunnel_buttons(open, service.as_ref().map(|s| &s.draft), index, cx)),
                None if state.opening.contains(&(item.id.clone(), port)) => {
                    row.child(ProgressRing::new(("port-opening", index)).size(px(16.0)))
                }
                None => row.child(
                    Button::new(("port-open", index))
                        .content(tr!("Open"))
                        .on_click(cx.listener(move |hub, _, _, cx| hub.open_port(port, false, cx))),
                ),
            };
            if let Some(service) = service.filter(|s| s.editable) {
                row = row.children(self.service_buttons(&item.id, service, index, cx));
            }
            section = section.child(row.children(is_saved.map(|is_saved| {
                let (glyph, label) = match is_saved {
                    true => (glyphs::UNPIN, tr!("Forget the port")),
                    false => (glyphs::PIN, tr!("Save the port")),
                };
                small_button("port-keep", port.into(), glyph, label)
                    .on_click(cx.listener(move |hub, _, _, cx| hub.keep_port(port, !is_saved, cx)))
            })));
        }
        let hub = cx.entity();
        let number = TextBox::new("port-number")
            .text(state.typed.clone())
            .placeholder(tr!("Another port"))
            .accessibility_label(tr!("Another port"))
            .on_text_changed(move |text, _, cx| {
                let text = text.to_string();
                hub.update(cx, |hub, cx| {
                    hub.ports.typed = text;
                    cx.notify();
                })
            });
        let typed = state.typed.trim().parse::<u16>().ok().filter(|p| *p > 0);
        let open = cx.listener(move |hub, _, _, cx| {
            if let Some(port) = typed {
                hub.ports.typed.clear();
                hub.open_port(port, false, cx);
            }
        });
        section = section.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w(px(0.0)).child(number))
                .child(Button::new("port-typed").disabled(typed.is_none()).content(tr!("Open")).on_click(open)),
        );
        if catalog.takes_services(&item.id) {
            let host = item.id.clone();
            let add = Button::new("service-new").stretch(true).content(tr!("Add a service")).on_click(cx.listener(
                move |hub, _, _, cx| {
                    hub.form = Some(Form::Service(ServiceForm::new(host.clone())));
                    cx.notify();
                },
            ));
            section = section.child(div().flex_none().child(add));
        }
        if matches!(item.kind, Kind::Container | Kind::Service) && state.declared.is_none() {
            let find = Button::new("ports-find")
                .stretch(true)
                .disabled(state.asking)
                .content(tr!("Find the ports"))
                .on_click(cx.listener(|hub, _, _, cx| hub.ask_ports(cx)));
            section = section.child(div().flex_none().child(find));
        }
        if state.declared.as_ref().is_some_and(BTreeSet::is_empty) {
            section = section.child(small(tr!("The container does not declare any port.")));
        }
        section = section.children(state.asking.then(|| ProgressRing::new("ports-busy").size(px(16.0))));
        Some(section.children(state.error.clone().map(|e| div().text_color(hsla(colors.critical)).child(e))))
    }

    /// Every open tunnel, for the top of the list of connections.
    pub fn open_tunnels(&self, colors: Colors, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let tunnels = &self.ports.tunnels;
        let rows = tunnels.iter().enumerate().map(|(index, open)| {
            let services = self.catalog.as_ref().map(|c| c.services(&open.id)).unwrap_or_default();
            let service = services.iter().map(|s| &s.draft).find(|s| s.port == open.port);
            let about = match service.filter(|s| !s.path.is_empty()) {
                Some(_) => address(open, service).into(),
                None => tr!("Port %{port} on localhost:%{local}", port = open.port, local = open.tunnel.local),
            };
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(colors.stroke)
                .bg(colors.card)
                .child(two_lines(open.name.clone(), about, colors).flex_1())
                .children(self.tunnel_buttons(open, service, index, cx))
        });
        let title = div().text_color(colors.secondary).child(tr!("Open ports"));
        (!tunnels.is_empty()).then(|| div().flex().flex_col().gap(px(8.0)).pb(px(12.0)).child(title).children(rows))
    }

    fn service_buttons(&self, host: &str, service: PortService, key: usize, cx: &mut Context<Self>) -> [Button; 2] {
        let (host, named) = (host.to_string(), Named { id: service.id.clone(), name: service.draft.name.clone() });
        let removed = host.clone();
        [
            small_button("service-edit", key, glyphs::EDIT, tr!("Edit service")).on_click(cx.listener(
                move |hub, _, _, cx| {
                    hub.form = Some(Form::Service(ServiceForm::edit(host.clone(), service.clone())));
                    cx.notify();
                },
            )),
            small_button("service-delete", key, glyphs::DELETE, tr!("Delete service")).on_click(cx.listener(
                move |hub, _, _, cx| {
                    hub.removing = Some(Removal::Service { host: removed.clone(), service: named.clone() });
                    cx.notify();
                },
            )),
        ]
    }

    /// `key` is the line, as two services can have the same port.
    fn tunnel_buttons(
        &self,
        open: &Open,
        service: Option<&ServiceDraft>,
        key: usize,
        cx: &mut Context<Self>,
    ) -> [Button; 3] {
        let local = open.tunnel.local;
        let address = service.map_or_else(|| Some(page(open.port, local)), |s| s.page(local));
        let copied = format!("localhost:{local}");
        let (id, port) = (open.id.clone(), open.port);
        [
            small_button("tunnel-browse", key, glyphs::GLOBE, tr!("Open in the browser"))
                .disabled(address.is_none())
                .on_click(move |_, _, cx| address.iter().for_each(|a| cx.open_url(a))),
            small_button("tunnel-copy", key, glyphs::COPY, tr!("Copy the address"))
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))),
            small_button("tunnel-close", key, glyphs::STOP, tr!("Close the port"))
                .on_click(cx.listener(move |hub, _, _, cx| hub.close_port(&id, port, cx))),
        ]
    }
}

/// What the button of the browser opens, to read it before.
fn address(open: &Open, service: Option<&ServiceDraft>) -> String {
    let local = open.tunnel.local;
    service.and_then(|s| s.page(local)).unwrap_or_else(|| format!("localhost:{local}"))
}

fn small_button(id: &'static str, key: usize, glyph: Glyph, label: SharedString) -> Button {
    let icon = FontIcon::new(glyph).font_size(16.0).into_any_element();
    Button::new((id, key)).subtle().accessibility_label(label).content(icon)
}
