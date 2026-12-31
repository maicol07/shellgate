//! A connection: its details, and everything that can be done with it.

use std::{sync::Arc, time::Duration};

use ratatui::{layout::Rect, style::Stylize};
use shellgate_core::{
    Action, Draft, Entrance, Failure, IconError, Item, Kind, LAST_WINDOW, LoginDraft, Mapped, Named, Png, Repository,
    Script, SshDraft, Step, check, file_icon, open_in_terminal, page, repository_icon, site_icon, steps, visible,
};

use super::{
    App, ago,
    dialog::{Field, Form, NEVER, Row},
    home::{dot, kind_name},
    log::LogView,
    ui::{ACCENT, BAD, Command, DIM, FAINT, Flow, GOOD, TEXT, Ui},
};
use crate::preview;

const ALL: &str = "All actions";
const SHELLS: [&str; 4] = ["bash", "zsh", "fish", "sh"];
/// When to look again after an action, whose effect is not immediate.
const AFTER: [Duration; 3] = [Duration::ZERO, Duration::from_secs(5), Duration::from_secs(15)];

/// A test of each step to a connection.
pub struct Diagnosis {
    id: String,
    steps: Vec<Step>,
    /// Steps before this one are fine.
    current: usize,
    failure: Option<Failure>,
}

fn action_name(action: Action) -> &'static str {
    match action {
        Action::Start => "Start",
        Action::Stop => "Stop",
        Action::Restart => "Restart",
        Action::Update => "Update image",
        Action::Scale(_) => "Scale…",
    }
}

fn arguments(id: &str, entrance: &Entrance) -> Vec<String> {
    let mut arguments = vec!["exec".to_string(), id.into()];
    if entrance.sudo {
        arguments.push("--sudo".into());
    }
    if let Some(shell) = &entrance.shell {
        arguments.extend(["--shell".into(), shell.clone()]);
    }
    arguments
}

impl App {
    /// The first ones are the most common: the line at the bottom shows those that fit.
    pub fn item_commands(&self, item: &Item) -> Vec<Command> {
        let mut commands = Vec::new();
        let mut add = |keys: &[&str], label: &str, run: fn(&mut App, &Item)| {
            let item = item.clone();
            commands.push(Command::new(keys, label, move |app| run(app, &item)));
        };
        let is_open = item.blocked.is_none();
        if is_open {
            add(&["Enter"], "Open here", |app, item| app.open_here(item, &Entrance::default()));
            add(&["t"], "New tab", |app, item| app.open_tab(item, &Entrance::default()));
        }
        add(&["a"], ALL, |app, _| app.show_item_menu());
        if item.files {
            add(&["f"], "Files", App::browse_item);
        }
        if item.logs {
            add(&["l"], "Log", App::open_log);
        }
        if is_open && item.kind != Kind::Local {
            add(&["p"], "Ports", App::show_ports);
            add(&["o"], "Open as…", App::choose_entrance);
        }
        if is_open && !self.scripts_for(item).is_empty() {
            add(&["x"], "Run a script…", App::choose_script);
        }
        let catalog = self.catalog.as_ref();
        if self.project.is_some() {
            add(&["g"], "Project…", |app, _| app.show_project());
        }
        let has_ports = catalog.is_some_and(|c| !c.ports(&item.id).is_empty());
        if is_open && (has_ports || self.has_clone(&item.id)) {
            add(&["v"], "Open environment", App::open_environment);
        }
        if is_open {
            add(&["Space"], "Mark", App::mark);
            add(&["c"], "Check the path", |app, item| app.diagnose(item));
            if catalog.is_some_and(|c| c.meter(&item.id).is_ok()) {
                add(&["u"], "CPU, memory and disk", App::show_usage);
            }
            add(&["y"], "Copy command", |app, item| app.copy(&format!("shellgate exec {}", item.id)));
        }
        if catalog.is_some_and(|c| c.is_linkable(&item.id)) {
            add(&["i"], "Icon in the app…", App::choose_icon);
        }
        if catalog.is_some_and(|c| !c.identities_for_group(&item.id).is_empty()) {
            add(&["d"], "Identity of its instances…", |app, item| app.choose_group_identity(&item.id));
        }
        if catalog.is_some_and(|c| c.missing_identity(&item.id).is_some()) {
            add(&["w"], "Choose the identity…", App::choose_missing);
        }
        if catalog.is_some_and(|c| !c.teams().is_empty() && c.is_shareable(&item.id)) {
            add(&["h"], "Share with a team…", App::share);
        }
        let label = if self.agents.contains(&item.id) { "Hide from AI agents" } else { "Show to AI agents" };
        add(&["m"], label, App::switch_agents);
        if item.editable {
            add(&["e"], "Edit", App::edit_connection);
            add(&["Del"], "Delete", App::ask_delete);
        }
        let actions = item.actions.iter().map(|action| {
            let (action, item) = (*action, item.clone());
            Command::new(&[], action_name(action), move |app| app.request(&item, action))
        });
        commands.extend(actions);
        commands
    }

    fn choose_missing(&mut self, item: &Item) {
        if let Some(identity) = self.catalog.as_ref().and_then(|c| c.missing_identity(&item.id)) {
            self.choose_identity(&identity);
        }
    }

    /// What an identity of a team is on this PC.
    pub fn choose_identity(&mut self, identity: &Named) {
        let identity = identity.clone();
        self.menu(format!("On this PC, “{}” is", identity.name), move |app| {
            let present = app.workspace.identities.get(&identity.id);
            let id = identity.id.clone();
            let title = format!("User for “{}”", identity.name);
            let user = if let Some(Mapped::User(user)) = present { user.clone() } else { String::new() };
            let ask = {
                let (id, user) = (id.clone(), user.clone());
                move |app: &mut App| {
                    let id = id.clone();
                    let field = Field::text("User", &user, "With the keys of the SSH agent");
                    app.form(&title, "Save", vec![field], move |app, form| {
                        let user = form.fields[0].value().trim().to_string();
                        if user.is_empty() {
                            return app.end_form(form.id, Err("The name of the user is needed.".into()));
                        }
                        app.end_form(form.id, Ok(()));
                        app.configure_workspace(|w| drop(w.identities.insert(id.clone(), Mapped::User(user))));
                    });
                }
            };
            let mut rows =
                vec![Row::new("Only a user name…", &user, ask).chosen(matches!(present, Some(Mapped::User(_))))];
            let known = app.catalog.as_ref().map(|c| c.personal_logins()).unwrap_or_default();
            rows.extend(known.into_iter().map(|own| {
                let (id, mapped) = (id.clone(), Mapped::Identity(own.id));
                let is_present = present == Some(&mapped);
                let choose = move |app: &mut App| {
                    app.configure_workspace(|w| drop(w.identities.insert(id.clone(), mapped.clone())));
                };
                Row::new(own.name, "its user name and key, not its password", choose).chosen(is_present)
            }));
            rows
        });
    }

    fn share(&mut self, item: &Item) {
        let teams = self.catalog.as_ref().map(|c| c.teams()).unwrap_or_default();
        if let [team] = &teams[..] {
            return self.confirm_share(item, team);
        }
        let item = item.clone();
        self.menu(format!("Share “{}” with", item.name), move |_| {
            let row = |team: &Named| {
                let (item, chosen) = (item.clone(), team.clone());
                Row::new(&team.name, "", move |app| app.confirm_share(&item, &chosen))
            };
            teams.iter().map(row).collect()
        });
    }

    fn confirm_share(&mut self, item: &Item, team: &Named) {
        let Some(catalog) = self.catalog.clone() else { return };
        let publication = match catalog.publication(&item.id, &team.id) {
            Ok(publication) => Arc::new(publication),
            Err(error) => return self.fail(error),
        };
        let about = "Everyone who can read the repository of the team will see only this:";
        let text = format!("{about}\n\n{}", preview(&publication));
        self.ask(format!("Share “{}” with “{}”?", item.name, team.name), &text, "Share", move |app| {
            let shared = publication.clone();
            app.configure_workspace(|w| w.map(&publication));
            app.change("Sharing", move |_| shared.publish(), |app, ()| app.say("Shared"));
        });
    }

    fn switch_agents(&mut self, item: &Item) {
        let shown = !self.agents.contains(&item.id);
        if let Err(error) = self.workspace.allow_agents(&item.id, shown) {
            return self.fail(error);
        }
        if shown {
            self.agents.insert(item.id.clone());
            let rest = if item.production { "They can only read it" } else { "Changes ask you first, in a window" };
            self.say(format!("AI agents see {}. {rest}", item.name));
        } else {
            self.agents.remove(&item.id);
            self.say(format!("AI agents no longer see {}", item.name));
        }
    }

    pub fn show_item_menu(&mut self) {
        let Some(item) = self.chosen_item().cloned() else { return };
        let mut commands = self.item_commands(&item);
        commands.retain(|c| c.label != ALL);
        self.menu(item.name.clone(), move |_| commands.iter().map(Row::from).collect());
    }

    pub fn draw_details(&self, item: &Item, ui: &mut Ui, area: Rect) {
        let mut flow = Flow::new(area, &self.home.scroll);
        let mut title = vec![item.name.clone().fg(TEXT).bold()];
        if item.production {
            title.push("  PRODUCTION".fg(BAD).bold());
        }
        flow.line(ui, title);
        let mut about = vec![kind_name(item.kind).fg(DIM)];
        if let Some(state) = &item.state {
            about.extend(["   ".into(), dot(item), format!(" {}", state.text).fg(DIM)]);
        }
        flow.line(ui, about);
        flow.line(ui, "");
        flow.line(ui, "○ This PC".fg(DIM));
        for (i, step) in item.path.iter().enumerate() {
            flow.line(ui, "│".fg(FAINT));
            let is_last = i + 1 == item.path.len();
            let color = if is_last { TEXT } else { DIM };
            flow.line(ui, vec![if is_last { "● ".fg(ACCENT) } else { "○ ".fg(DIM) }, step.clone().fg(color)]);
        }
        flow.line(ui, "");
        if let Some(reason) = &item.blocked {
            flow.text(ui, &format!("It cannot be opened: {reason}"), BAD);
            flow.line(ui, "");
        }
        let mut commands = self.item_commands(item);
        // Here they all are.
        commands.retain(|c| c.label != ALL);
        flow.buttons(ui, &commands);
        let label = match item.kind {
            Kind::Container => "Image or node",
            Kind::Kubernetes => "Namespace",
            Kind::Service => "Image",
            _ => "Address",
        };
        flow.field(ui, label, &item.detail);
        flow.field(ui, "Public IP", item.public_ip.as_deref().unwrap_or_default());
        flow.field(ui, "Site", item.site.as_deref().unwrap_or_default());
        flow.field(ui, "Tags", &item.tags.join(", "));
        flow.field(ui, "Last used", &item.last_used.map(ago).unwrap_or_default());
        let refreshed = item.source.as_ref().zip(self.catalog.as_ref()).and_then(|(s, c)| c.refreshed(s));
        flow.field(ui, "Refreshed", &refreshed.map(ago).unwrap_or_default());
        self.draw_project(item, ui, &mut flow);
        self.draw_ports(item, ui, &mut flow);
        flow.field(ui, "Notes", item.notes.as_deref().unwrap_or_default());
        flow.end(ui, &self.home.scroll);
    }

    pub fn open_here(&mut self, item: &Item, entrance: &Entrance) {
        match &item.blocked {
            Some(reason) => self.fail(reason),
            None => self.run_outside(arguments(&item.id, entrance)),
        }
    }

    pub fn open_tab(&mut self, item: &Item, entrance: &Entrance) {
        if let Err(error) = open_in_terminal(&self.settings.opener(LAST_WINDOW), &self.workspace, item, entrance) {
            self.fail(error);
        }
    }

    fn choose_entrance(&mut self, item: &Item) {
        let item = item.clone();
        let root = ("Root".to_string(), Entrance { sudo: true, shell: None });
        let shells = SHELLS.map(|s| (s.to_string(), Entrance { sudo: false, shell: Some(s.into()) }));
        let ways: Vec<_> = std::iter::once(root).chain(shells).collect();
        self.menu(format!("Open {} as", item.name), move |_| {
            let row = |(name, entrance): &(String, Entrance)| {
                let (here, tab) = ((item.clone(), entrance.clone()), (item.clone(), entrance.clone()));
                let mut row = Row::new(name, "", move |app| app.open_here(&here.0, &here.1));
                row.more = vec![Command::new(&["t"], "New tab", move |app| {
                    app.dialogs.pop();
                    app.open_tab(&tab.0, &tab.1);
                })];
                row
            };
            ways.iter().map(row).collect()
        });
    }

    /// Scripts for another kind of shell cannot run there.
    fn scripts_for(&self, item: &Item) -> Vec<Script> {
        let Some(route) = self.catalog.as_ref().and_then(|c| c.route(&item.id).ok()) else { return Vec::new() };
        self.scripts.iter().filter(|s| s.command(&route).is_ok()).cloned().collect()
    }

    fn choose_script(&mut self, item: &Item) {
        let item = item.clone();
        let scripts = self.scripts_for(&item);
        self.search_menu(format!("Run on {}", item.name), move |_| {
            let row = |script: &Script| {
                let chosen = (item.clone(), script.clone());
                Row::new(&script.name, script.shell.clone().unwrap_or_default(), move |app| {
                    app.confirm_script(&chosen.0, &chosen.1);
                })
            };
            scripts.iter().map(row).collect()
        });
    }

    /// Always shows what is going to run: others may be able to change the scripts of a vault.
    fn confirm_script(&mut self, item: &Item, script: &Script) {
        let production = if item.production { "This is a production system.\n" } else { "" };
        let warning = "Whoever can write in the vault can change this script: read it before running it.";
        let text = format!("{production}{warning}\n\n{}", visible(&script.text));
        let title = format!("Run “{}” on “{}”?", script.name, item.name);
        let (item, script) = (item.clone(), script.clone());
        self.ask(title, &text, "Run", move |app| {
            let digest = script.digest();
            // It refuses any other text than the one that was shown.
            let run = ["run", &script.id, &item.id, "--approved", &digest, "--wait"].map(String::from).to_vec();
            app.run_outside(run);
        });
    }

    fn request(&mut self, item: &Item, action: Action) {
        if let Action::Scale(now) = action {
            let item = item.clone();
            let field = Field::text("Number of tasks", &now.to_string(), "");
            return self.form(format!("Scale {}", item.name), "Scale", vec![field], move |app, form| {
                match form.fields[0].value().trim().parse() {
                    Ok(count) => {
                        app.end_form(form.id, Ok(()));
                        app.confirm_action(&item, Action::Scale(count));
                    }
                    Err(_) => app.end_form(form.id, Err("This is not a number.".into())),
                }
            });
        }
        self.confirm_action(item, action);
    }

    fn confirm_action(&mut self, item: &Item, action: Action) {
        // Turning something off is never a surprise, and production even less so.
        let ask = action == Action::Stop || action == Action::Scale(0) || (item.production && action.interrupts());
        let item = item.clone();
        if !ask {
            return self.act(&item, action);
        }
        let production = if item.production { "This is a production system.\n" } else { "" };
        let name = action_name(action).trim_end_matches('…');
        let title = format!("{name} “{}”?", item.name);
        let text = format!("{production}Whoever is using it will be disconnected.");
        self.ask(title, &text, name, move |app| app.act(&item, action));
    }

    fn act(&mut self, item: &Item, action: Action) {
        let Some(catalog) = self.catalog.clone() else { return };
        let (id, source) = (item.id.clone(), item.source.clone());
        let name = action_name(action).trim_end_matches('…');
        let (label, done) = (format!("{name}: {}", item.name), format!("{name}: {} accepted it", item.name));
        self.work(
            label,
            move || catalog.act(&id, action).map_err(|e| e.to_string()),
            move |app, result| match result {
                Ok(()) => {
                    app.say(done);
                    for wait in AFTER {
                        let source = source.clone();
                        app.after(wait, move |app| app.refresh(source.iter().cloned().collect()));
                    }
                }
                Err(error) => app.fail(error),
            },
        );
    }

    fn open_log(&mut self, item: &Item) {
        let Some(catalog) = self.catalog.clone() else { return };
        match LogView::open(&catalog, item, None) {
            Ok(log) => {
                self.log = Some(log);
                self.page = super::Page::Log;
            }
            Err(error) => self.fail(error),
        }
    }

    // The path.

    fn diagnose(&mut self, item: &Item) {
        let Some(catalog) = &self.catalog else { return };
        match steps(catalog, &item.id) {
            Ok(steps) => {
                self.check = Some(Diagnosis { id: item.id.clone(), steps, current: 0, failure: None });
                self.check_current();
                self.show_diagnosis(&item.name);
            }
            Err(error) => self.fail(error),
        }
    }

    /// Tests the current step, and the next ones as long as they work.
    fn check_current(&mut self) {
        let (Some(diagnosis), Some(catalog)) = (&mut self.check, self.catalog.clone()) else { return };
        diagnosis.failure = None;
        let Some(step) = diagnosis.steps.get(diagnosis.current).cloned() else { return };
        let (id, tested) = (diagnosis.id.clone(), (diagnosis.id.clone(), step.clone()));
        self.work(
            format!("Checking {}", step.name),
            move || check(&catalog, &id, &step),
            move |app, result| {
                // The user may be checking another connection now.
                let Some(diagnosis) = &mut app.check else { return };
                if diagnosis.id != tested.0 || diagnosis.steps.get(diagnosis.current) != Some(&tested.1) {
                    return;
                }
                match result {
                    Ok(()) => {
                        diagnosis.current += 1;
                        app.check_current();
                    }
                    Err(failure) => diagnosis.failure = Some(failure),
                }
            },
        );
    }

    fn show_diagnosis(&mut self, name: &str) {
        self.menu(format!("Path to {name}"), |app| {
            let Some(diagnosis) = &app.check else { return Vec::new() };
            let mut rows = Vec::new();
            for (i, step) in diagnosis.steps.iter().enumerate() {
                let (mark, color, detail) = match (i.cmp(&diagnosis.current), &diagnosis.failure) {
                    (std::cmp::Ordering::Less, _) => ("✓", GOOD, ""),
                    (std::cmp::Ordering::Greater, _) => ("○", FAINT, ""),
                    (_, Some(_)) => ("✗", BAD, ""),
                    (_, None) => ("…", ACCENT, "checking"),
                };
                rows.push(Row::note(&step.name, detail).marked(mark, color));
            }
            if let Some(failure) = &diagnosis.failure {
                rows.push(Row::note("", ""));
                let lines = super::ui::wrap(&super::sentence(&failure.to_string()), 90);
                rows.extend(lines.into_iter().map(|l| Row::note(l, "")));
                rows.push(Row::note("", ""));
                rows.push(Row::new("Try again from here", "", App::check_current).stays());
            } else if diagnosis.current == diagnosis.steps.len() {
                rows.push(Row::note("", ""));
                rows.push(Row::note("Everything answers.", ""));
            }
            rows
        });
    }

    // Changes of the vault.

    pub fn new_connection(&mut self) {
        let Some(category) = self.catalog.as_ref().and_then(|c| c.new_category()) else {
            return self.fail("this workspace is read-only: add a vault in the settings");
        };
        let ssh =
            SshDraft { host: Some(String::new()), port: 22, gateway: None, login: LoginDraft::User(String::new()) };
        self.connection_form(None, Draft { category, ssh: Some(ssh), ..Default::default() });
    }

    fn edit_connection(&mut self, item: &Item) {
        match self.catalog.as_ref().and_then(|c| c.draft(&item.id)) {
            Some(draft) => self.connection_form(Some(item.id.clone()), draft),
            None => self.fail("this entry cannot be edited"),
        }
    }

    fn connection_form(&mut self, id: Option<String>, draft: Draft) {
        let Some(catalog) = self.catalog.clone() else { return };
        let mut identities = catalog.identities_for(id.as_deref());
        let mut gateways = catalog.gateways_for(id.as_deref());
        gateways.retain(|g| Some(&g.id) != id.as_ref());
        if let Some(ssh) = &draft.ssh {
            // What this PC does not know stays as it is, unless the user chooses something else.
            keep(&mut gateways, ssh.gateway.as_ref(), "This PC, or an entry that is not readable");
            let identity = if let LoginDraft::Identity(id) = &ssh.login { Some(id) } else { None };
            keep(&mut identities, identity, "An identity that is not readable");
        }
        // What is inside another system follows it.
        let mut categories = catalog.categories_for(id.as_deref());
        let has_categories = !categories.is_empty();
        keep(&mut categories, Some(&draft.category), "A category that is not readable");
        let options = |first: &str, named: &[Named]| {
            std::iter::once(first.to_string()).chain(named.iter().map(|n| n.name.clone())).collect()
        };
        let mut fields = vec![Field::text("Name", &draft.name, "")];
        if let Some(ssh) = &draft.ssh {
            let (user, login) = match &ssh.login {
                LoginDraft::User(user) => (user.as_str(), 0),
                LoginDraft::Identity(id) => ("", identities.iter().position(|i| i.id == *id).map_or(0, |i| i + 1)),
            };
            let gateway = ssh.gateway.as_ref().and_then(|id| gateways.iter().position(|g| g.id == *id));
            let hint = if ssh.host.is_none() { "Empty for the default user of the image" } else { "" };
            let mut host = Field::text("Host", ssh.host.as_deref().unwrap_or_default(), "");
            if ssh.host.is_none() {
                // AWS gives the address: the field is never shown.
                host.only = Some(NEVER);
            }
            fields.extend([
                host,
                Field::text("Port", &ssh.port.to_string(), ""),
                Field::choice("Sign in with", options("User of the connection", &identities), login),
                Field { only: Some((3, 0)), ..Field::text("User", user, hint) },
                Field::choice(
                    "Go through",
                    options("Nothing: connect directly", &gateways),
                    gateway.map_or(0, |i| i + 1),
                ),
            ]);
        }
        let names = categories.iter().map(|c| c.name.clone()).collect();
        let at = categories.iter().position(|c| c.id == draft.category).unwrap_or(0);
        let category = Field::choice("Category", names, at);
        fields.extend([
            if has_categories { category } else { Field { only: Some(NEVER), ..category } },
            Field::text("Tags", &draft.tags.join(", "), "Separated by commas. “prod” marks a production system"),
            Field::lines("Notes", &draft.notes),
        ]);
        let title = if id.is_some() { "Edit" } else { "New SSH connection" };
        self.form(title, "Save", fields, move |app, form| {
            let draft = match finished(&draft, form, &identities, &gateways, &categories) {
                Ok(draft) => draft,
                Err(error) => return app.end_form(form.id, Err(error)),
            };
            let (catalog, id) = (catalog.clone(), id.clone());
            let save = move || catalog.save(id.as_deref(), &draft).map_err(|e| super::sentence(&e.to_string()));
            app.submit(form, save, |app, id| {
                app.home.wanted = Some(id);
                app.changed();
            });
        });
    }

    fn ask_delete(&mut self, item: &Item) {
        let production = if item.production { "This is a production system.\n" } else { "" };
        let text = format!(
            "{production}The connection disappears from every device that uses the vault. The remote system does not change."
        );
        let id = item.id.clone();
        self.ask(format!("Delete “{}”?", item.name), &text, "Delete", move |app| {
            let id = id.clone();
            app.change("Deleting", move |c| c.delete(&id), |app, ()| app.say("Deleted"));
        });
    }

    // The icon, that only the window of Shellgate shows.

    fn choose_icon(&mut self, item: &Item) {
        let Some(catalog) = &self.catalog else { return };
        let id = item.id.clone();
        let linked = catalog.repository(&id).map(|(r, _)| (r.clone(), catalog.repository_owner(&id)));
        let ports = self.ports.of(&id);
        self.icon_menu(id, linked, ports);
    }

    /// The icon of a category, a service or an identity.
    pub fn choose_other_icon(&mut self, named: &Named) {
        self.icon_menu(named.id.clone(), None, Vec::new());
    }

    fn icon_menu(&mut self, id: String, linked: Option<(Repository, String)>, ports: Vec<(u16, u16)>) {
        let has_icon = self.catalog.as_ref().is_some_and(|c| c.icon(&id).is_some());
        self.menu("Icon in the window of Shellgate", move |_| {
            let mut rows = Vec::new();
            if let Some(linked) = &linked {
                let linked = linked.clone();
                rows.push(Row::new("From the repository", linked.0.title(), move |app| {
                    let repository = linked.0.clone();
                    app.set_icon(linked.1.clone(), move || repository_icon(&repository).map(Some));
                }));
            }
            for (port, local) in ports.clone() {
                let id = id.clone();
                rows.push(Row::new(format!("From the site on port {port}"), "", move |app| {
                    app.set_icon(id.clone(), move || site_icon(&page(port, local)).map(Some));
                }));
            }
            let site = id.clone();
            rows.push(Row::new("From a site…", "", move |app| {
                let (id, field) = (site.clone(), Field::text("Address of the site", "", "Such as example.com"));
                app.form("Icon from a site", "Use", vec![field], move |app, form| {
                    let address = form.fields[0].value();
                    app.end_form(form.id, Ok(()));
                    app.set_icon(id.clone(), move || site_icon(&address).map(Some));
                });
            }));
            let file = id.clone();
            rows.push(Row::new("From a file…", "", move |app| {
                let (id, field) = (file.clone(), Field::text("Image of this PC", "", "Its path"));
                app.form("Icon from a file", "Use", vec![field], move |app, form| {
                    // Explorer copies a path with its quotes.
                    let path = form.fields[0].value().trim().trim_matches('"').to_string();
                    app.end_form(form.id, Ok(()));
                    app.set_icon(id.clone(), move || file_icon(path.as_ref()).map(Some));
                });
            }));
            if has_icon {
                let id = id.clone();
                rows.push(Row::new("Usual icon", "", move |app| app.set_icon(id.clone(), || Ok(None))));
            }
            rows
        });
    }

    fn set_icon(&mut self, id: String, find: impl FnOnce() -> Result<Option<Png>, IconError> + Send + 'static) {
        let set = move |catalog: &shellgate_core::Catalog| Ok::<_, IconError>(catalog.set_icon(&id, find()?.as_ref())?);
        self.change("Looking for the icon", set, |app, ()| app.say("The icon is in the vault"));
    }
}

pub fn keep(known: &mut Vec<Named>, id: Option<&String>, name: &str) {
    if let Some(id) = id.filter(|id| known.iter().all(|n| n.id != **id)) {
        known.push(Named { id: id.clone(), name: name.into() });
    }
}

/// The entry with what the user has written in the form.
fn finished(
    draft: &Draft,
    form: &Form,
    identities: &[Named],
    gateways: &[Named],
    categories: &[Named],
) -> Result<Draft, String> {
    let count = form.fields.len();
    let text = |index: usize| form.fields[index].value().trim().to_string();
    let tags = text(count - 2).split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect();
    let category = categories[form.fields[count - 3].index()].id.clone();
    let mut draft = Draft { name: text(0), tags, notes: form.fields[count - 1].value(), category, ..draft.clone() };
    if let Some(ssh) = &mut draft.ssh {
        ssh.host = ssh.host.is_some().then(|| text(1));
        ssh.port = text(2).parse().ok().filter(|p| *p > 0).ok_or("The port is a number from 1 to 65535.")?;
        let named =
            |named: &[Named], index: usize| index.checked_sub(1).and_then(|i| named.get(i)).map(|n| n.id.clone());
        ssh.login = match named(identities, form.fields[3].index()) {
            Some(id) => LoginDraft::Identity(id),
            None => LoginDraft::User(text(4)),
        };
        ssh.gateway = named(gateways, form.fields[5].index());
    }
    Ok(draft)
}
