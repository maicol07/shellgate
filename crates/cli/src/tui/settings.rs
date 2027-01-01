//! Settings of this PC: workspaces, SSH agents, passwords, editor and clones.

use ratatui::{crossterm::event::KeyEvent, layout::Rect, style::Stylize};
use shellgate_core::{
    KEYRING, Mapped, Named, Settings, SharedPassword, SharedState, Terminal, Workspace, bridge_agent, clone, connect,
    create_team, editors, has_xpipe, remote_url, running_agents, terminals, unbridge_agent, visible, xpipe_dir,
};

use super::{
    App,
    dialog::{Field, Row},
    ui::{ACCENT, Command, Cursor, TEXT, Ui, act, movement},
};
use crate::{PasswordFrom, agent_action, approve_password, set_password, shared_text};

const STORE: &str = if cfg!(windows) { "keyring of Windows" } else { "Keychain" };

/// How to add Shellgate to Claude Code.
const MCP: &str = "claude mcp add --scope user shellgate -- shellgate mcp";

#[derive(Default)]
pub struct Config {
    cursor: Cursor,
}

/// An address can contain an access token.
fn without_login(remote: &str) -> String {
    match remote.split_once("://").map(|(scheme, rest)| (scheme, rest.split_once('@'))) {
        Some((scheme, Some((_, rest)))) => format!("{scheme}://{rest}"),
        _ => remote.into(),
    }
}

impl App {
    /// Changes the settings as they are now on the disk: the window of Shellgate may have changed them.
    fn configure(&mut self, change: impl FnOnce(&mut Settings)) {
        let saved = Settings::load().and_then(|mut settings| {
            change(&mut settings);
            settings.save().map(|()| settings)
        });
        match saved {
            Ok(settings) => {
                self.settings = settings;
                self.reload();
            }
            Err(error) => self.fail(error),
        }
    }

    pub fn configure_workspace(&mut self, change: impl FnOnce(&mut Workspace)) {
        let name = self.workspace.name.clone();
        self.configure(|settings| {
            if let Some(workspace) = settings.workspaces.iter_mut().find(|w| w.name == name) {
                change(workspace);
            }
        });
    }

    pub fn choose_workspace(&mut self) {
        self.menu("Workspace", |app| {
            let row = |workspace: &Workspace| {
                let name = workspace.name.clone();
                let is_present = app.workspace.name == name && app.workspace.only.is_none();
                Row::new(name.clone(), "", move |app| app.use_workspace(&name)).chosen(is_present)
            };
            let mut rows: Vec<Row> = app.settings.workspaces.iter().map(row).collect();
            rows.push(Row::new("Create a new vault…", "", App::create_vault));
            rows.push(Row::new("Add a vault…", "", App::new_vault));
            rows
        });
    }

    fn use_workspace(&mut self, name: &str) {
        let Some(workspace) = self.settings.workspaces.iter().find(|w| w.name == name).cloned() else { return };
        // Nothing of the previous one stays on the screen.
        (self.workspace, self.catalog, self.items) = (workspace, None, Vec::new());
        (self.home, self.many, self.cleanup) = Default::default();
        (self.project, self.log, self.check) = (None, None, None);
        self.questions.clear();
        self.asked.clear();
        self.configure(|s| s.active = name.into());
        self.sync();
    }

    /// What to start from, when there is no vault to show.
    pub fn choose_vault(&mut self) {
        self.fail("no vault yet: choose one here, or in the settings");
        self.menu("Where are your connections?", |_| {
            let xpipe = has_xpipe().then(|| {
                Row::new("Use the vault of XPipe", "found on this PC, read-only", |app| {
                    app.notice = None;
                    app.workspace.xpipe = true;
                    app.configure_workspace(|w| w.xpipe = true);
                })
            });
            let others = [
                Row::new("Create a new vault…", "empty, only on this PC", App::create_vault),
                Row::new("Add a vault…", "from its git repository", App::new_vault),
            ];
            xpipe.into_iter().chain(others).collect()
        });
    }

    fn create_vault(&mut self) {
        let fields = vec![Field::text("Name of the workspace", "Personal", "You can put it in a git repository later")];
        self.form("Create a new vault", "Create", fields, |app, form| {
            let name = form.fields[0].value().trim().to_string();
            if name.is_empty() {
                return app.end_form(form.id, Err("The name is needed.".into()));
            }
            let work = move || {
                let mut settings = Settings::load().map_err(|e| e.to_string())?;
                settings.create_vault(&name).map_err(|e| super::sentence(&e.to_string()))?;
                settings.save().map_err(|e| e.to_string())?;
                Ok(settings)
            };
            app.submit(form, work, App::use_new_vault);
        });
    }

    fn use_new_vault(&mut self, settings: Settings) {
        self.notice = None;
        self.settings = settings;
        let name = self.settings.active().name.clone();
        self.use_workspace(&name);
    }

    fn connect_vault(&mut self) {
        let hint = "Empty and private: the key of the vault goes in it, and opens its passwords";
        let fields = vec![Field::text("Git repository", "", hint)];
        self.form("Put this vault in a git repository", "Connect", fields, |app, form| {
            let remote = form.fields[0].value().trim().to_string();
            let Some(dir) = app.workspace.local_vault().cloned() else { return };
            if remote.is_empty() {
                return app.end_form(form.id, Err("The repository is needed.".into()));
            }
            let work = move || connect(&remote, &dir).map_err(|e| super::sentence(&e.to_string()));
            app.submit(form, work, |app, ()| app.reload());
        });
    }

    fn new_vault(&mut self) {
        let remote = xpipe_dir().ok().and_then(|dir| remote_url(&dir));
        let name = if remote.is_some() { "Personal" } else { "" };
        let hint = if remote.is_some() {
            "The one that XPipe uses on this PC"
        } else {
            "The git repository of an XPipe vault"
        };
        let fields = vec![
            Field::text("Name of the workspace", name, "An existing one gets another vault"),
            Field::text("Git repository", remote.as_deref().unwrap_or_default(), hint),
            Field::switch("Also show, read-only, what XPipe does not synchronize", remote.is_some()),
        ];
        self.form("Add a vault", "Add", fields, |app, form| {
            let (name, remote) = (form.fields[0].value().trim().to_string(), form.fields[1].value().trim().to_string());
            if name.is_empty() || remote.is_empty() {
                return app.end_form(form.id, Err("Both the name and the repository are needed.".into()));
            }
            let xpipe = form.fields[2].index() == 1;
            let work = move || {
                let mut settings = Settings::load().map_err(|e| e.to_string())?;
                let dir = settings.clone_dir(&remote).map_err(|e| e.to_string())?;
                clone(&remote, &dir).map_err(|e| super::sentence(&e.to_string()))?;
                settings.add_vault(&name, dir, xpipe);
                settings.save().map_err(|e| e.to_string())?;
                Ok(settings)
            };
            app.submit(form, work, App::use_new_vault);
        });
    }

    fn new_team(&mut self) {
        let hint = "It must not contain a vault yet";
        let fields = vec![Field::text("Name of the team", "", ""), Field::text("Git repository", "", hint)];
        self.form("Create a team", "Create", fields, |app, form| {
            let (name, remote) = (form.fields[0].value().trim().to_string(), form.fields[1].value().trim().to_string());
            if name.is_empty() || remote.is_empty() {
                return app.end_form(form.id, Err("Both the name and the repository are needed.".into()));
            }
            let work = move || {
                let dir = Settings::load().map_err(|e| e.to_string())?.clone_dir(&remote).map_err(|e| e.to_string())?;
                create_team(&name, &remote, &dir).map_err(|e| super::sentence(&e.to_string()))?;
                Ok(dir)
            };
            app.submit(form, work, |app, dir| app.configure_workspace(|w| w.vaults.push(dir)));
        });
    }

    fn setting_rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::note("WORKSPACE", "")];
        rows.push(Row::new("Workspace", &self.workspace.name, App::choose_workspace));
        if let Some(only) = &self.workspace.only {
            rows.push(Row::note("Vault given on the command line, read-only", only.display().to_string()));
            return rows;
        }
        let local = self.workspace.local_vault().map(|_| "only on this PC".to_string());
        let is_local = local.is_some();
        let vaults: Vec<String> = local.into_iter().chain(self.remotes.iter().map(|r| without_login(r))).collect();
        rows.push(match vaults.is_empty() {
            true => Row::note("Vault", "read-only, from the XPipe vault on this PC"),
            false => Row::note("Vault", vaults.join(", ")),
        });
        if is_local {
            rows.push(Row::new("Put this vault in a git repository…", "", App::connect_vault));
        }
        rows.push(Row::new("Create a new vault…", "empty, only on this PC", App::create_vault));
        rows.push(Row::new("Add a vault…", "", App::new_vault));
        rows.extend([Row::note("", ""), Row::note("TEAMS", "")]);
        if let Some(catalog) = &self.catalog {
            rows.extend(catalog.teams().into_iter().map(|t| Row::note(t.name, "")));
            for (identity, mapped) in catalog.team_identities() {
                let shown = match mapped {
                    None => "to choose".into(),
                    Some(Mapped::User(user)) => format!("the user {user}"),
                    Some(Mapped::Identity(id)) => catalog.name(id),
                };
                rows.push(Row::new(identity.name.clone(), shown, move |app| app.choose_identity(&identity)));
            }
        }
        rows.push(Row::new("Identities…", "add, change and delete", App::show_identities));
        rows.push(Row::new("Create a team…", "to join one, add its vault", App::new_team));
        rows.extend([Row::note("", ""), Row::note("SSH AGENT", "")]);
        let agent = self.workspace.agent.clone();
        let shown = agent.as_deref().unwrap_or("OpenSSH default").to_string();
        rows.push(Row::new("Agent of the workspace", shown, move |app| {
            app.choose_agent("OpenSSH default", agent.clone(), |workspace, agent| workspace.agent = agent);
        }));
        let identities = self.catalog.as_ref().map(|c| c.identities()).unwrap_or_default();
        for identity in &identities {
            let agent = self.workspace.agents.get(&identity.id).cloned();
            let shown = agent.as_deref().unwrap_or("same as the workspace").to_string();
            let id = identity.id.clone();
            rows.push(Row::new(format!("Agent of {}", identity.name), shown, move |app| {
                let id = id.clone();
                app.choose_agent("Same as the workspace", agent.clone(), move |workspace, agent| {
                    match agent {
                        Some(agent) => workspace.agents.insert(id.clone(), agent),
                        None => workspace.agents.remove(&id),
                    };
                });
            }));
        }
        for distribution in &self.distributions {
            let is_on = self.settings.bridges.contains_key(distribution);
            let name = distribution.clone();
            let detail = if is_on { "uses the agent of Windows in the shells of Shellgate" } else { "off" };
            rows.push(Row::new(format!("Agent in {distribution}"), detail, move |app| app.bridge(&name, !is_on)));
        }
        if !identities.is_empty() {
            rows.extend([Row::note("", ""), Row::note("PASSWORDS", "")]);
        }
        for identity in identities {
            let shown = match self.workspace.passwords.get(&identity.id).map(String::as_str) {
                None => "asked every time".to_string(),
                Some(KEYRING) => format!("in the {STORE}"),
                Some(reference) => reference.into(),
            };
            rows.push(Row::new(format!("Password of {}", identity.name), shown, move |app| {
                app.choose_password(&identity);
            }));
        }
        rows.extend([Row::note("", ""), Row::note("AI AGENTS", "")]);
        rows.push(Row::note("Connections they see", self.agents.len().to_string()));
        let sees_all = self.workspace.agents_see_all;
        let shown = if sees_all { "shown, except those of the teams" } else { "hidden" };
        rows.push(Row::new("Connections you said nothing about", shown, move |app| {
            app.configure_workspace(|w| w.agents_see_all = !sees_all);
        }));
        rows.push(Row::new("What they did", "", App::show_agents));
        rows.push(Row::new("Copy the MCP command", MCP, |app| app.copy(MCP)));
        rows.extend([Row::note("", ""), Row::note("REFRESH", "")]);
        let is_on = self.settings.auto_refresh;
        let shown = if is_on { "every 5 minutes, what you have refreshed once" } else { "off" };
        let switch = move |app: &mut App| app.configure(|s| s.auto_refresh = !is_on);
        rows.push(Row::new("AWS, Kubernetes and Docker", shown, switch));
        rows.extend([Row::note("", ""), Row::note("FILES AND PROJECTS", "")]);
        let known: Vec<&str> = editors().into_iter().map(|(name, _)| name).collect();
        let editor = known.iter().find(|n| Some(**n) == self.settings.editor.as_deref()).or(known.first());
        rows.push(Row::new("Editor", editor.copied().unwrap_or("none found"), |app| {
            app.menu("Editor for the files of other systems", |app| {
                let known: Vec<&str> = editors().into_iter().map(|(name, _)| name).collect();
                let present = known.iter().position(|n| Some(*n) == app.settings.editor.as_deref()).unwrap_or(0);
                let row = |(i, name): (usize, &&'static str)| {
                    let name = *name;
                    Row::new(name, "", move |app| app.configure(|s| s.editor = Some(name.into()))).chosen(i == present)
                };
                known.iter().enumerate().map(row).collect()
            });
        }));
        rows.push(Row::new("Terminal", self.settings.terminal.name(), |app| {
            app.menu("Terminal for the connections", |app| {
                let row = |terminal: Terminal| {
                    let is_present = app.settings.terminal == terminal;
                    let choose = move |app: &mut App| match terminal {
                        Terminal::Custom => app.custom_terminal(),
                        _ => app.configure(|s| s.terminal = terminal),
                    };
                    Row::new(terminal.name(), "", choose).chosen(is_present)
                };
                terminals().into_iter().map(row).collect()
            });
        }));
        // Only WSL gives a choice.
        if cfg!(windows) {
            let place = |system: &Option<String>| system.as_ref().map_or("Windows".into(), |d| format!("WSL: {d}"));
            rows.push(Row::new("New clones go in", place(&self.settings.distribution), move |app| {
                app.menu("New clones go in", move |app| {
                    let systems = std::iter::once(None).chain(app.distributions.iter().cloned().map(Some));
                    let row = |system: Option<String>| {
                        let is_present = app.settings.distribution == system;
                        let name = place(&system);
                        Row::new(name, "", move |app| app.configure(|s| s.distribution = system.clone()))
                            .chosen(is_present)
                    };
                    systems.map(row).collect()
                });
            }));
        }
        rows.push(Row::new("Hosts for the other programs", "writes a file for ~/.ssh/config", App::export_hosts));
        rows
    }

    fn custom_terminal(&mut self) {
        let hint = "$CMD is the script that opens the connection: myterminal -e $CMD";
        let fields = vec![Field::text("Command", &self.settings.terminal_command, hint)];
        self.form("Custom terminal", "Save", fields, |app, form| {
            let command = form.fields[0].value().trim().to_string();
            if command.is_empty() {
                return app.end_form(form.id, Err("The command is needed.".into()));
            }
            app.end_form(form.id, Ok(()));
            app.configure(|s| {
                s.terminal = Terminal::Custom;
                s.terminal_command = command;
            });
        });
    }

    fn show_agents(&mut self) {
        let records = match self.workspace.records(200) {
            Ok(records) => records,
            Err(error) => return self.fail(error),
        };
        self.menu("What AI agents did", move |_| match records.is_empty() {
            true => vec![Row::note("Nothing yet", "")],
            false => records.iter().map(|r| Row::note(visible(&agent_action(r)).replace('\n', " "), "")).collect(),
        });
    }

    fn choose_agent(
        &mut self,
        none: &'static str,
        present: Option<String>,
        set: impl Fn(&mut Workspace, Option<String>) + 'static,
    ) {
        let mut agents = running_agents();
        // The chosen agent stays in the list even when it is not running.
        agents.extend(present.iter().filter(|p| !agents.contains(p)).cloned().collect::<Vec<_>>());
        let set = std::rc::Rc::new(set);
        self.menu("SSH agent", move |_| {
            let row = |agent: Option<String>| {
                let (set, name) = (set.clone(), agent.clone().unwrap_or(none.into()));
                let is_present = agent == present;
                Row::new(name, "", move |app| app.configure_workspace(|w| set(w, agent.clone()))).chosen(is_present)
            };
            std::iter::once(None).chain(agents.iter().cloned().map(Some)).map(row).collect()
        });
    }

    fn bridge(&mut self, distribution: &str, on: bool) {
        let name = distribution.to_string();
        let work = move || {
            let done = if on { bridge_agent(&name).map(drop) } else { unbridge_agent(&name) };
            (done.map_err(|e| e.to_string()), Settings::load())
        };
        self.work(format!("Changing {distribution}"), work, |app, (done, settings)| {
            if let Ok(settings) = settings {
                app.settings = settings;
            }
            match done {
                Ok(()) => app.say("Done"),
                Err(error) => app.fail(error),
            }
        });
    }

    pub fn choose_password(&mut self, identity: &Named) {
        let identity = identity.clone();
        let targets = self.catalog.as_ref().map(|c| c.password_targets(&identity.id)).unwrap_or_default();
        let is_kept = self.workspace.passwords.contains_key(&identity.id);
        let title = format!("Password of {}", identity.name);
        let shared = self.catalog.as_ref().and_then(|c| c.shared_password(&identity.id));
        // Without targets the user has not said yet what the identity is.
        let shared = shared.filter(|s| s.state != SharedState::Approved && !s.targets.is_empty());
        self.menu(title, move |_| {
            let mut rows = vec![Row::note("Only these systems will receive it:", "")];
            rows.extend(targets.iter().map(|t| Row::note(format!("  {t}"), "")));
            rows.push(Row::note("", ""));
            let ask = |label: &'static str, field: fn() -> Field, from: fn(String) -> PasswordFrom| {
                let identity = identity.clone();
                move |app: &mut App| {
                    let identity = identity.clone();
                    app.form(label, "Save", vec![field()], move |app, form| {
                        let result = app.keep_password(&identity, from(form.fields[0].value()));
                        app.end_form(form.id, result);
                    });
                }
            };
            let secret = ask("Password in the keyring", || Field::secret("Password"), PasswordFrom::Keyring);
            rows.push(Row::new(format!("Keep it in the {STORE}…"), "", secret));
            let reference = || Field::text("Reference", "op://", "Such as op://Private/server/password");
            let reference = ask("Password in 1Password", reference, PasswordFrom::OnePassword);
            rows.push(Row::new("Read it from 1Password…", "", reference));
            if let Some(shared) = &shared {
                let (identity, shared) = (identity.clone(), shared.clone());
                let approve = move |app: &mut App| app.ask_shared_password(&identity, &shared);
                rows.push(Row::new("Use the one that the team shares…", "from your 1Password", approve));
            }
            if is_kept {
                let identity = identity.clone();
                rows.push(Row::new("Ask every time", "forgets the saved one", move |app| {
                    if let Err(error) = app.keep_password(&identity, PasswordFrom::Nowhere) {
                        app.fail(error);
                    }
                }));
            }
            rows
        });
    }

    /// What is approved is what the user has read here, even if the vault changes in the meantime.
    fn ask_shared_password(&mut self, identity: &Named, shared: &SharedPassword) {
        let (text, title) = (shared_text(shared), format!("Shared password of {}", identity.name));
        let (id, shared) = (identity.id.clone(), shared.clone());
        self.ask(title, &text, "Use it", move |app| {
            let Some(catalog) = app.catalog.clone() else { return };
            match approve_password(&catalog, &id, &shared) {
                Ok(settings) => {
                    app.settings = settings;
                    app.reload();
                }
                Err(error) => app.fail(error),
            }
        });
    }

    fn keep_password(&mut self, identity: &Named, from: PasswordFrom) -> Result<(), String> {
        let catalog = self.catalog.clone().ok_or("the vault is not open")?;
        set_password(&catalog, &identity.id, from).map_err(|e| super::sentence(&e.to_string()))?;
        self.settings = Settings::load().map_err(|e| e.to_string())?;
        self.reload();
        Ok(())
    }

    fn export_hosts(&mut self) {
        let Some(catalog) = &self.catalog else { return };
        match catalog.export_hosts() {
            Ok(file) => {
                let line = format!("Include \"{}\"", file.display().to_string().replace('\\', "/"));
                self.menu("Add this line at the top of ~/.ssh/config", move |_| {
                    let text = line.clone();
                    vec![Row::note(&line, ""), Row::new("Copy the line", "", move |app| app.copy(&text))]
                });
            }
            Err(error) => self.fail(error),
        }
    }

    pub fn settings_key(&mut self, key: KeyEvent) -> bool {
        if let Some(by) = movement(&key, 10) {
            self.step_settings(by);
            return true;
        }
        false
    }

    pub fn settings_commands(&self) -> Vec<Command> {
        vec![Command::new(&["Enter", "Space"], "Change", |app| {
            app.press_setting(app.setting_at(&app.setting_rows()));
        })]
    }

    /// The titles are not places where the cursor can be.
    fn setting_at(&self, rows: &[Row]) -> usize {
        let at = self.config.cursor.at.min(rows.len() - 1);
        (at..rows.len()).chain((0..at).rev()).find(|i| rows[*i].run.is_some()).unwrap_or(0)
    }

    fn step_settings(&mut self, by: isize) {
        let rows = self.setting_rows();
        let places: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].run.is_some()).collect();
        let present = places.iter().position(|p| *p == self.setting_at(&rows)).unwrap_or(0);
        let next = present.saturating_add_signed(by).min(places.len() - 1);
        self.config.cursor.at = places[next];
    }

    fn press_setting(&mut self, index: usize) {
        self.config.cursor.at = index;
        if let Some(run) = self.setting_rows().get(index).and_then(|r| r.run.clone()) {
            run(self);
        }
    }

    pub fn draw_settings(&self, ui: &mut Ui, area: Rect) {
        ui.put(Rect { height: 1, ..area }, "Settings of this PC".fg(TEXT).bold());
        let list = Rect { y: area.y + 2, height: area.height.saturating_sub(2), width: area.width.min(110), ..area };
        ui.wheel(list, |app, by| app.step_settings(by.signum()));
        let rows = self.setting_rows();
        let at = self.setting_at(&rows);
        // From the title of its group.
        let window = self.config.cursor.window_at(if at == 1 { 0 } else { at }, list.height, rows.len());
        let column = Row::column(&rows);
        for (i, y) in window.clone().zip(list.y..) {
            let place = Rect { y, height: 1, width: list.width.saturating_sub(1), ..list };
            let row = &rows[i];
            row.draw(ui, place, i == at, column);
            if row.run.is_some() {
                ui.hit(place, act(move |app| app.press_setting(i)));
            } else if row.detail.is_empty() {
                ui.put(place, format!(" {}", row.text).fg(ACCENT));
            }
        }
        ui.scrollbar(list, window.start, rows.len());
    }
}
