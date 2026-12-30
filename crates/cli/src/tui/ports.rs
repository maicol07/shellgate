//! Ports of the connections, and the tunnels that are open.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    time::{Duration, Instant},
};

use ratatui::style::Stylize;
use shellgate_core::{
    Entrance, Item, Kind, Named, PortService, Protocol, ServiceDraft, Tunnel, declared_ports, page, web_page,
};

use super::{
    App,
    dialog::{Field, Row},
    ui::{ACCENT, Command, DIM, FAINT, Flow, GOOD, Ui},
};

/// How often to look for tunnels that ended by themselves.
const POLL: Duration = Duration::from_secs(2);

const PROTOCOLS: [Protocol; 4] = [Protocol::None, Protocol::Http, Protocol::Https, Protocol::Custom];

fn service_row(host: &str, service: &PortService) -> Row {
    let text = format!("{}, port {}", service.draft.name, service.draft.port);
    if !service.editable {
        return Row::note(text, "made by XPipe, or read-only");
    }
    let (host, edited) = (host.to_string(), service.clone());
    let mut row = Row::new(text, "Enter changes it", move |app| app.service_form(&host, Some(&edited))).stays();
    let named = Named { id: service.id.clone(), name: service.draft.name.clone() };
    let icon = named.clone();
    row.more = vec![
        Command::new(&["i"], "Icon…", move |app| app.choose_other_icon(&icon)),
        Command::new(&["Del"], "Delete", move |app| {
            let id = named.id.clone();
            let about =
                "The service disappears from every device that uses the vault. The remote system does not change.";
            app.confirm_removal(&named.name, about, move |c| c.delete(&id));
        }),
    ];
    row
}

#[derive(Default)]
pub struct Ports {
    open: Vec<Open>,
    opening: HashSet<(String, u16)>,
    /// What a container declares, by its id.
    declared: BTreeMap<String, BTreeSet<u16>>,
    looked: Option<Instant>,
}

struct Open {
    id: String,
    name: String,
    port: u16,
    tunnel: Tunnel,
}

impl Ports {
    pub fn count(&self) -> usize {
        self.open.iter().filter(|o| !o.tunnel.is_direct()).count()
    }

    pub fn has(&self, id: &str) -> bool {
        self.open.iter().any(|o| o.id == id)
    }

    /// The open ports of a connection, each with the one of this PC.
    pub fn of(&self, id: &str) -> Vec<(u16, u16)> {
        self.open.iter().filter(|o| o.id == id).map(|o| (o.port, o.tunnel.local)).collect()
    }
}

impl App {
    pub fn show_ports(&mut self, item: &Item) {
        let shown = item.clone();
        self.menu(format!("Ports of {}", item.name), move |app| app.port_rows(&shown));
    }

    /// Where each port comes from, and whether the user keeps it. The services of XPipe have their own menu.
    fn known_ports(&self, id: &str) -> BTreeMap<u16, (String, Option<bool>)> {
        let typed = || (String::new(), Some(false));
        let mut ports = BTreeMap::new();
        for port in self.ports.declared.get(id).into_iter().flatten() {
            ports.insert(*port, ("declared by the container".to_string(), Some(false)));
        }
        for (port, _) in self.ports.of(id) {
            ports.entry(port).or_insert_with(typed);
        }
        for (_, port) in self.ports.opening.iter().filter(|(of, _)| of == id) {
            ports.entry(*port).or_insert_with(typed);
        }
        for port in self.catalog.iter().flat_map(|c| c.ports(id)) {
            let source = match port.service {
                Some(name) => (name, None),
                None => ("saved".into(), Some(true)),
            };
            ports.insert(port.number, source);
        }
        ports
    }

    fn port_rows(&self, item: &Item) -> Vec<Row> {
        let mut rows = Vec::new();
        for (port, (source, is_saved)) in self.known_ports(&item.id) {
            let local = self.ports.of(&item.id).into_iter().find(|(p, _)| *p == port).map(|(_, local)| local);
            let is_opening = self.ports.opening.contains(&(item.id.clone(), port));
            let chosen = item.clone();
            let mut row = Row::new(port.to_string(), source, move |app| match local {
                Some(_) => app.close_port(&chosen.id, port),
                None => app.open_port(&chosen, port, false),
            });
            if let Some(local) = local {
                row = row.marked("●", GOOD);
                row.detail = format!("localhost:{local}  {}", row.detail);
            } else if is_opening {
                row = row.marked("…", ACCENT);
            } else {
                row = row.marked("○", FAINT);
            }
            let chosen = item.clone();
            row.more = vec![Command::new(&["b"], "Browser", move |app| app.open_port(&chosen, port, true))];
            if let Some(local) = local {
                row.more.push(Command::new(&["y"], "Copy address", move |app| app.copy(&format!("localhost:{local}"))));
            }
            if let Some(is_saved) = is_saved {
                let (id, label) = (item.id.clone(), if is_saved { "Forget" } else { "Save" });
                row.more.push(Command::new(&["s"], label, move |app| {
                    let id = id.clone();
                    app.change("Saving the port", move |c| c.save_port(&id, port, !is_saved), |_, ()| {});
                }));
            }
            rows.push(row.stays());
        }
        if let Some(catalog) = &self.catalog
            && (catalog.takes_services(&item.id) || !catalog.services(&item.id).is_empty())
        {
            let chosen = item.clone();
            rows.push(Row::new("Services…", "of XPipe", move |app| app.show_services(&chosen)).stays());
        }
        let chosen = item.clone();
        rows.push(
            Row::new("Another port…", "", move |app| {
                let (item, field) = (chosen.clone(), Field::text("Port", "", ""));
                app.form("Open a port", "Open", vec![field], move |app, form| {
                    match form.fields[0].value().trim().parse() {
                        Ok(port) if port > 0 => {
                            app.end_form(form.id, Ok(()));
                            app.open_port(&item, port, false);
                        }
                        _ => app.end_form(form.id, Err("A port is a number from 1 to 65535.".into())),
                    }
                });
            })
            .stays(),
        );
        if matches!(item.kind, Kind::Container | Kind::Kubernetes) && !self.ports.declared.contains_key(&item.id) {
            let id = item.id.clone();
            rows.push(
                Row::new("Ask the container", "for the ports it declares", move |app| app.ask_ports(&id)).stays(),
            );
        }
        rows
    }

    fn ask_ports(&mut self, id: &str) {
        let Some(catalog) = self.catalog.clone() else { return };
        let (id, asked) = (id.to_string(), id.to_string());
        let work = move || declared_ports(&catalog, &asked).map_err(|e| e.to_string());
        self.work("Asking for the ports", work, move |app, result| match result {
            Ok(ports) => {
                if ports.is_empty() {
                    app.say("It declares no ports");
                }
                app.ports.declared.insert(id, ports);
            }
            Err(error) => app.fail(error),
        });
    }

    fn open_port(&mut self, item: &Item, port: u16, browsing: bool) {
        let open = self.ports.of(&item.id).into_iter().find(|(p, _)| *p == port);
        if let Some((_, local)) = open.filter(|_| browsing) {
            self.browse_port(&item.id, port, local);
        }
        let Some(catalog) = self.catalog.clone() else { return };
        let key = (item.id.clone(), port);
        if open.is_some() || !self.ports.opening.insert(key.clone()) {
            return;
        }
        let (id, name) = (item.id.clone(), item.name.clone());
        let work = move || Tunnel::open(&catalog, &id, port, None);
        self.work(format!("Opening port {port}"), work, move |app, result| {
            app.ports.opening.remove(&key);
            match result {
                Ok(tunnel) => {
                    if browsing {
                        app.browse_port(&key.0, port, tunnel.local);
                    }
                    app.say(format!("Port {port} of {name} is on localhost:{}", tunnel.local));
                    app.ports.open.push(Open { id: key.0, name, port, tunnel });
                }
                Err(error) => app.fail(format!("{name}, port {port}: {error}")),
            }
        });
    }

    /// Opens the site on a port, as its service says or if one answers: databases and others have none.
    fn browse_port(&mut self, id: &str, port: u16, local: u16) {
        if let Some(service) = self.catalog.as_ref().and_then(|c| c.service_on(id, port)) {
            return match service.page(local) {
                Some(page) => self.browse(&page),
                None => self.say(format!("Only XPipe opens “{}”, with a command", service.name)),
            };
        }
        self.work(
            "Looking for a site",
            move || web_page(port, local),
            move |app, found| match found {
                Some(page) => app.browse(&page),
                None => app.say(format!("No site answers on {}", page(port, local))),
            },
        );
    }

    fn close_port(&mut self, id: &str, port: u16) {
        let closed: Vec<Open> = self.ports.open.extract_if(.., |o| o.id == id && o.port == port).collect();
        // It waits for the process to end.
        self.work(format!("Closing port {port}"), move || drop(closed), |_, ()| {});
    }

    /// Removes the tunnels that ended by themselves.
    pub fn watch_tunnels(&mut self) {
        if self.ports.open.is_empty() || self.ports.looked.is_some_and(|l| l.elapsed() < POLL) {
            return;
        }
        self.ports.looked = Some(Instant::now());
        let ended: Vec<Open> = self.ports.open.extract_if(.., |o| !o.tunnel.is_open()).collect();
        for Open { name, port, .. } in &ended {
            self.fail(format!("the connection to port {port} of {name} ended"));
        }
    }

    fn show_services(&mut self, item: &Item) {
        let host = item.id.clone();
        self.menu(format!("Services of {}", item.name), move |app| {
            let Some(catalog) = &app.catalog else { return Vec::new() };
            let mut rows: Vec<Row> = catalog.services(&host).iter().map(|s| service_row(&host, s)).collect();
            if catalog.takes_services(&host) {
                let host = host.clone();
                rows.push(Row::new("New service…", "", move |app| app.service_form(&host, None)).stays());
            }
            rows
        });
    }

    fn service_form(&mut self, host: &str, service: Option<&PortService>) {
        let new = ServiceDraft { name: String::new(), port: 80, protocol: Protocol::Http, path: String::new() };
        let draft = service.map_or(new, |s| s.draft.clone());
        let is_custom = draft.protocol == Protocol::Custom;
        let names =
            ["Not specified", "HTTP", "HTTPS", "Command of XPipe"].into_iter().take(if is_custom { 4 } else { 3 });
        let at = PROTOCOLS.iter().position(|p| *p == draft.protocol).unwrap_or(0);
        let fields = vec![
            Field::text("Name", &draft.name, ""),
            Field::text("Port", &draft.port.to_string(), ""),
            Field::choice("Protocol", names.map(String::from).collect(), at),
            Field::text("Path", &draft.path, "The page to open, such as /login. Only for HTTP and HTTPS"),
        ];
        let (host, id) = (host.to_string(), service.map(|s| s.id.clone()));
        let title = if id.is_some() { "Edit service" } else { "New service" };
        self.form(title, "Save", fields, move |app, form| {
            let text = |index: usize| form.fields[index].value().trim().to_string();
            let Ok(port) = text(1).parse() else {
                return app.end_form(form.id, Err("A port is a number from 1 to 65535.".into()));
            };
            let protocol = PROTOCOLS[form.fields[2].index()];
            let path = if matches!(protocol, Protocol::Http | Protocol::Https) { text(3) } else { String::new() };
            let draft = ServiceDraft { name: text(0), port, protocol, path };
            let (host, id) = (host.clone(), id.clone());
            app.submit_change(form, move |c| c.save_service(&host, id.as_deref(), &draft));
        });
    }

    pub fn show_tunnels(&mut self) {
        self.menu("Open ports", |app| {
            let row = |open: &Open| {
                let (id, port, local) = (open.id.clone(), open.port, open.tunnel.local);
                let browsed = id.clone();
                let detail = format!("localhost:{local}  Enter closes it");
                let mut row =
                    Row::new(format!("{}, port {port}", open.name), detail, move |app| app.close_port(&id, port));
                row.more = vec![
                    Command::new(&["b"], "Browser", move |app| app.browse_port(&browsed, port, local)),
                    Command::new(&["y"], "Copy address", move |app| app.copy(&format!("localhost:{local}"))),
                ];
                row.marked("●", GOOD).stays()
            };
            app.ports.open.iter().map(row).collect()
        });
    }

    /// Opens what is needed to work on a connection: its saved ports with their sites, the clone, and a terminal.
    pub fn open_environment(&mut self, item: &Item) {
        for port in self.catalog.as_ref().map(|c| c.ports(&item.id)).unwrap_or_default() {
            self.open_port(item, port.number, true);
        }
        self.open_in_last_ide();
        // In a tab, so that the ports stay in sight.
        self.open_tab(item, &Entrance::default());
    }

    pub fn draw_ports(&self, item: &Item, ui: &mut Ui, flow: &mut Flow) {
        let ports = self.known_ports(&item.id);
        if ports.is_empty() {
            return;
        }
        flow.line(ui, "");
        flow.line(ui, "Ports".fg(FAINT));
        let open = self.ports.of(&item.id);
        for (port, (source, _)) in ports {
            let mut line = vec![format!("{port:<6}").into()];
            match open.iter().find(|(p, _)| *p == port) {
                Some((_, local)) => line.push(format!("localhost:{local}").fg(GOOD)),
                None => line.push(source.fg(DIM)),
            }
            flow.line(ui, line);
        }
    }
}
