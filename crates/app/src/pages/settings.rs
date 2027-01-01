//! Settings of this PC: workspaces, SSH agents and window material.

use std::{path::PathBuf, rc::Rc};

use crate::ui::{
    self, Button, ComboBox, HAS_MICA, Header, SETTINGS_WINDOW, Screen, ScrollViewer, SettingsCard, SettingsExpander,
    SettingsGroup, SettingsIcon, TextBox, ToggleSwitch,
    icons::{Glyph, glyphs},
};
use gpui::{
    AnyElement, App, AsyncApp, Bounds, Context, Entity, IntoElement, ParentElement, Render, SharedString, Styled,
    WeakEntity, Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use shellgate_core::{
    Language, Logos, Settings, Terminal, Workspace, WorkspaceError, bridge_agent, clone, connect, editors, has_xpipe,
    remote_url, running_agents, terminals, unbridge_agent, xpipe_dir,
};

use crate::{
    hub::{Hub, Page},
    text,
    widgets::{Colors, column, document},
};

/// Each language in its own words, so that everyone finds theirs.
const LANGUAGES: [(Language, &str); 2] = [(Language::English, "English"), (Language::Italian, "Italiano")];

const LOGOS: [Logos; 4] = [Logos::Off, Logos::Site, Logos::Google, Logos::DuckDuckGo];

#[derive(Default)]
pub struct NewVault {
    name: String,
    remote: String,
    xpipe: bool,
    cloning: bool,
    /// The name of the workspace for a vault only on this PC.
    local: String,
    /// The repository where the one of the active workspace has to go.
    target: String,
    connecting: bool,
}

impl Hub {
    /// Saves a change of the settings, and shows the connections again.
    pub fn configure(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        match self.settings.save() {
            Ok(()) => self.reload(cx),
            Err(error) => self.error = Some(error.to_string().into()),
        }
        cx.notify();
    }

    pub fn settings_page(&self, colors: Colors, cx: &mut Context<Self>) -> Screen {
        let header = Header { title: tr!("Settings"), ..Default::default() };
        document("settings", Some(1000.0), header, self.settings_of([VAULTS, SSH, FILES, AGENTS, GENERAL], colors, cx))
    }

    /// Shows the settings, where the programs of this system have them.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        if !SETTINGS_WINDOW {
            self.page = Page::Settings;
            self.select(None, cx);
            return cx.notify();
        }
        let hub = cx.entity();
        // The window draws this, which is borrowed now.
        cx.defer(move |cx| {
            let open = hub.read(cx).settings_window;
            if open.is_some_and(|open| open.update(cx, |_, window, _| window.activate_window()).is_ok()) {
                return;
            }
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(680.0), px(520.0)), cx))),
                window_min_size: Some(size(px(560.0), px(320.0))),
                is_minimizable: false,
                titlebar: Some(ui::titlebar(tr!("Settings"))),
                ..Default::default()
            };
            crate::ui::open_window(options, hub.read(cx).settings.mica_alt, cx, move |window, cx| {
                hub.update(cx, |hub, _| hub.settings_window = Some(window.window_handle()));
                cx.new(|cx| {
                    cx.observe(&hub, |_, _, cx| cx.notify()).detach();
                    SettingsWindow { hub }
                })
            });
        });
    }

    /// Those of some of the `panes`.
    fn settings_of(&self, panes: impl IntoIterator<Item = usize>, colors: Colors, cx: &mut Context<Self>) -> gpui::Div {
        let sections = panes.into_iter().flat_map(|pane| match pane {
            VAULTS => vec![
                (tr!("Workspaces and vaults"), self.workspace_settings(cx)),
                (tr!("Teams"), self.team_settings(cx)),
            ],
            SSH => vec![(tr!("SSH agent"), self.ssh_settings(colors, cx))],
            FILES => vec![(tr!("Files and projects"), self.project_settings(cx))],
            AGENTS => vec![(tr!("AI agents"), self.agents_settings(colors, cx))],
            _ => vec![
                (tr!("In the background"), self.background_settings(cx)),
                (tr!("Appearance"), self.appearance_settings(cx)),
            ],
        });
        let sections: Vec<_> = sections.collect();
        let sections = sections.into_iter().map(|(title, cards)| SettingsGroup { title: Some(title), cards });
        column().children(self.error_bar(cx)).children(sections)
    }

    fn workspace_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let active = self.settings.active();
        let names: Vec<String> = self.settings.workspaces.iter().map(|w| w.name.clone()).collect();
        let hub = cx.entity();
        let workspaces = ComboBox::new("workspace")
            .width(260.0)
            .accessibility_label(tr!("Active workspace"))
            .selected_index(names.iter().position(|n| *n == active.name))
            .items(names.clone())
            .on_selection_changed(move |index, _, cx| {
                let Some(name) = index.and_then(|i| names.get(i)).cloned() else { return };
                hub.update(cx, |hub, cx| {
                    hub.selected = None;
                    hub.questions.clear();
                    hub.live.clear();
                    hub.configure(|s| s.active = name, cx);
                    hub.sync(cx);
                })
            });
        let local = active.local_vault();
        let vaults = match active.vaults.is_empty() {
            true => tr!("Read-only, from the XPipe vault on this PC"),
            false => {
                let local = local.map(|_| tr!("Only on this PC").to_string());
                let all = local.into_iter().chain(self.remotes.iter().map(|r| without_login(r)));
                all.collect::<Vec<_>>().join(", ").into()
            }
        };
        let mut cards = vec![card(glyphs::LIBRARY, tr!("Active workspace"), vaults, workspaces)];
        cards.extend(local.map(|dir| self.connect_form(dir.clone(), cx)));
        cards.extend([self.local_form(cx), self.new_vault(cx)]);
        cards
    }

    /// What to start from, when there is no vault to show.
    pub fn welcome_page(&self, cx: &mut Context<Self>) -> Screen {
        let header = Header { title: tr!("Welcome to Shellgate"), ..Default::default() };
        let xpipe = has_xpipe().then(|| {
            let choose = Button::new("use-xpipe")
                .accent()
                .content(tr!("Use"))
                .on_click(cx.listener(|hub, _, _, cx| hub.configure(|s| s.active_mut().xpipe = true, cx)));
            let detail = tr!("Found on this PC. Its connections are read-only until you add its git repository.");
            card(glyphs::LIBRARY, tr!("Use the vault of XPipe"), detail, choose)
        });
        let cards = xpipe.into_iter().chain([self.local_form(cx), self.new_vault(cx)]).collect();
        let choices = SettingsGroup { title: Some(tr!("Choose where your connections are")), cards };
        document("welcome", Some(1000.0), header, column().children(self.error_bar(cx)).child(choices))
    }

    fn ssh_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let active = self.settings.active();
        let agents = Rc::new(running_agents());
        let agent =
            agent_box("agent", tr!("OpenSSH default"), &agents, active.agent.as_ref(), cx, |workspace, agent| {
                workspace.agent = agent;
            });
        let identities = self.catalog.as_ref().map(|c| c.identities()).unwrap_or_default();
        let identities = identities.into_iter().map(|identity| {
            let chosen = active.agents.get(&identity.id);
            let id = format!("agent/{}", identity.id);
            let choose = agent_box(id, tr!("Same as the workspace"), &agents, chosen, cx, move |workspace, agent| {
                match agent {
                    Some(agent) => workspace.agents.insert(identity.id.clone(), agent),
                    None => workspace.agents.remove(&identity.id),
                };
            });
            row(identity.name, tr!("SSH agent of the identity"), choose, colors)
        });
        let identities: Vec<gpui::Div> = identities.collect();
        let mut cards = vec![card(glyphs::PERMISSIONS, tr!("Agent of the workspace"), agents_found(&agents), agent)];
        if !identities.is_empty() {
            let detail = tr!("For those that do not use the one of the workspace");
            cards.push(expander("identities", glyphs::CONTACT, tr!("Agents of the identities"), detail, identities));
        }
        let bridges = self.bridges(colors, cx);
        if !bridges.is_empty() {
            let detail = tr!("WSL uses the agent of Windows, through a systemd service");
            cards.push(expander("bridges", glyphs::COMMAND_PROMPT, tr!("Agent in WSL"), detail, bridges));
        }
        cards
    }

    fn background_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = cx.entity();
        let refresh = ToggleSwitch::new("auto-refresh")
            .is_on(self.settings.auto_refresh)
            .on_content(tr!("On"))
            .off_content(tr!("Off"))
            .accessibility_label(tr!("Automatic refresh"))
            .on_change(move |on, _, cx| hub.update(cx, |hub, cx| hub.configure(|s| s.auto_refresh = on, cx)));
        let refreshed = tr!(
            "The state of AWS, Kubernetes and Docker, at the start and every 5 minutes. Only for those that you have already refreshed once. AWS may open its sign-in page."
        );
        let hub = cx.entity();
        let metrics = ToggleSwitch::new("auto-metrics")
            .is_on(self.settings.auto_metrics)
            .on_content(tr!("On"))
            .off_content(tr!("Off"))
            .accessibility_label(tr!("Automatic metrics"))
            .on_change(move |on, _, cx| hub.update(cx, |hub, cx| hub.configure(|s| s.auto_metrics = on, cx)));
        let measured = tr!(
            "The overview of a system connects over SSH or WSL to measure it. For the others, and when this is off, there is a button."
        );
        vec![
            card(glyphs::REFRESH, tr!("Automatic refresh"), refreshed, refresh),
            card(glyphs::HEALTH, tr!("Automatic metrics"), measured, metrics),
        ]
    }

    fn appearance_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = cx.entity();
        let dock = ToggleSwitch::new("dock-terminal")
            .is_on(self.settings.dock_terminal)
            .on_content(tr!("On"))
            .off_content(tr!("Off"))
            .accessibility_label(tr!("Terminal in this window"))
            .on_change(move |on, _, cx| {
                hub.update(cx, |hub, cx| {
                    if !on {
                        hub.move_terminal(true, cx);
                    }
                    hub.configure(|s| s.dock_terminal = on, cx)
                })
            });
        let docked = tr!("The terminals opened here stay in a tab of Shellgate");
        let hub = cx.entity();
        let mica = ToggleSwitch::new("mica")
            .is_on(self.settings.mica_alt)
            .on_content(tr!("On"))
            .off_content(tr!("Off"))
            .accessibility_label("Mica Alt")
            .on_change(move |on, window, cx| {
                crate::ui::set_mica_alt(on, window, cx);
                hub.update(cx, |hub, cx| hub.configure(|s| s.mica_alt = on, cx))
            });
        let language = LANGUAGES.iter().position(|(l, _)| *l == self.settings.language);
        let hub = cx.entity();
        let languages = ComboBox::new("language")
            .width(260.0)
            .accessibility_label(tr!("Language"))
            .selected_index(language)
            .items(LANGUAGES.map(|(_, name)| name.to_string()))
            .on_selection_changed(move |index, _, cx| {
                let Some((language, _)) = index.and_then(|i| LANGUAGES.get(i)).copied() else { return };
                rust_i18n::set_locale(locale(language));
                #[cfg(target_os = "macos")]
                crate::platform::menu_bar::translate(cx);
                hub.update(cx, |hub, cx| hub.configure(|s| s.language = language, cx))
            });
        let detail = tr!("Some messages of other programs stay in English");
        let hub = cx.entity();
        let logos = ComboBox::new("logos")
            .width(260.0)
            .accessibility_label(tr!("Logos of the sites"))
            .selected_index(LOGOS.iter().position(|l| *l == self.settings.active().logos))
            .items(LOGOS.map(|logos| match logos {
                Logos::Off => tr!("Off"),
                Logos::Site => tr!("From the site itself"),
                Logos::Google => "Google".into(),
                Logos::DuckDuckGo => "DuckDuckGo".into(),
            }))
            .on_selection_changed(move |index, _, cx| {
                let Some(logos) = index.and_then(|i| LOGOS.get(i)).copied() else { return };
                hub.update(cx, |hub, cx| {
                    hub.logos_wanted = true;
                    hub.configure(|s| s.active_mut().logos = logos, cx)
                })
            });
        let about = tr!(
            "In place of the usual icons, for this workspace. Refresh the state to find the sites of EC2 and Kubernetes. Google and DuckDuckGo learn the names of your systems."
        );
        let known = terminals();
        let hub = cx.entity();
        let programs = ComboBox::new("terminal")
            .width(260.0)
            .accessibility_label(tr!("Terminal"))
            .selected_index(known.iter().position(|t| *t == self.settings.terminal))
            .items(known.iter().map(|t| match t {
                Terminal::Console => tr!("Console of Windows"),
                Terminal::Custom => tr!("Custom command"),
                other => other.name().into(),
            }))
            .on_selection_changed(move |index, _, cx| {
                let Some(terminal) = index.and_then(|i| known.get(i)).copied() else { return };
                hub.update(cx, |hub, cx| hub.configure(|s| s.terminal = terminal, cx))
            });
        let program = card(glyphs::COMMAND_PROMPT, tr!("Terminal"), tr!("Where the connections open"), programs);
        let custom = (self.settings.terminal == Terminal::Custom).then(|| {
            let hub = cx.entity();
            let line = TextBox::new("terminal-command")
                .width(260.0)
                .placeholder("myterminal -e $CMD")
                .text(self.settings.terminal_command.clone())
                .on_text_changed(move |text, _, cx| {
                    let text = text.to_string();
                    hub.update(cx, |hub, cx| {
                        // At every letter: the connections stay as they are.
                        hub.settings.terminal_command = text;
                        if let Err(error) = hub.settings.save() {
                            hub.error = Some(error.to_string().into());
                        }
                        cx.notify();
                    })
                });
            let detail = tr!("$CMD is the script that opens the connection");
            card(glyphs::EDIT, tr!("Command of the terminal"), detail, line)
        });
        let shared = self.shared_bar().map(IntoElement::into_any_element);
        let terminal = (self.settings.terminal == Terminal::WindowsTerminal)
            .then(|| card(glyphs::COMMAND_PROMPT, tr!("Terminal in this window"), docked, dock));
        let others = [
            card(glyphs::PICTURE, tr!("Logos of the sites"), about, logos),
            card(glyphs::TIME_LANGUAGE, tr!("Language"), detail, languages),
        ];
        let mica = HAS_MICA.then(|| card(glyphs::COLOR, "Mica Alt", tr!("Stronger window tint"), mica));
        std::iter::once(program).chain(custom).chain(terminal).chain(shared).chain(others).chain(mica).collect()
    }

    fn project_settings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let known: Vec<&str> = editors().into_iter().map(|(name, _)| name).collect();
        let chosen = known.iter().position(|n| Some(*n) == self.settings.editor.as_deref()).unwrap_or(0);
        let hub = cx.entity();
        let editor = ComboBox::new("editor")
            .width(260.0)
            .accessibility_label(tr!("Editor"))
            .selected_index(Some(chosen))
            .items(known.iter().map(|n| n.to_string()))
            .on_selection_changed(move |index, _, cx| {
                let Some(name) = index.and_then(|i| known.get(i)).copied() else { return };
                hub.update(cx, |hub, cx| hub.configure(|s| s.editor = Some(name.into()), cx))
            });
        let systems: Vec<Option<String>> =
            std::iter::once(None).chain(self.distributions.iter().cloned().map(Some)).collect();
        let hub = cx.entity();
        let projects = ComboBox::new("projects")
            .width(260.0)
            .accessibility_label(tr!("New clones"))
            .selected_index(systems.iter().position(|s| *s == self.settings.distribution))
            .items(systems.iter().map(|s| s.as_ref().map_or("Windows".into(), |s| format!("WSL: {s}"))))
            .on_selection_changed(move |index, _, cx| {
                let Some(system) = index.and_then(|i| systems.get(i)).cloned() else { return };
                hub.update(cx, |hub, cx| hub.configure(|s| s.distribution = system, cx))
            });
        let detail = tr!("For the projects without a choice of their own");
        let mut cards = vec![card(glyphs::EDIT, tr!("Editor"), tr!("For the files of other systems"), editor)];
        // Only WSL gives a choice.
        if cfg!(windows) {
            cards.push(card(glyphs::FOLDER, tr!("New clones"), detail, projects));
        }
        cards
    }

    /// A switch for each WSL distribution that can use the agent of Windows.
    fn bridges(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let bridge = |distribution: &String| {
            let (hub, chosen) = (cx.entity(), distribution.clone());
            let on = self.settings.bridges.get(distribution);
            let label = tr!("Agent in %{name}", name = distribution);
            let detail = match on {
                Some(socket) => tr!("In the shells of Shellgate. Elsewhere: SSH_AUTH_SOCK=%{socket}", socket = socket),
                None => tr!("Off"),
            };
            let switch = ToggleSwitch::new(SharedString::from(format!("bridge/{distribution}")))
                .accessibility_label(label.clone())
                .is_on(on.is_some())
                .on_content(tr!("On"))
                .off_content(tr!("Off"))
                .disabled(self.bridging)
                .on_change(move |on, _, cx| hub.update(cx, |hub, cx| hub.bridge(chosen.clone(), on, cx)));
            row(label, detail, switch, colors)
        };
        self.distributions.iter().map(bridge).collect()
    }

    fn bridge(&mut self, distribution: String, on: bool, cx: &mut Context<Self>) {
        self.bridging = true;
        let work = cx.background_spawn(async move {
            let done = match on {
                true => bridge_agent(&distribution).map(drop),
                false => unbridge_agent(&distribution),
            };
            (done, Settings::load())
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let (done, settings) = work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.bridging = false;
                if let Ok(settings) = settings {
                    hub.settings.bridges = settings.bridges;
                }
                hub.error = done.err().map(|e| text::bridge_error(&e));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn vault_field(
        &self,
        id: &'static str,
        value: &str,
        cx: &mut Context<Self>,
        set: fn(&mut NewVault, String),
    ) -> TextBox {
        let hub = cx.entity();
        let is_busy = self.new_vault.cloning || self.new_vault.connecting;
        TextBox::new(id).text(value.to_string()).disabled(is_busy).on_text_changed(move |text, _, cx| {
            let text = text.to_string();
            hub.update(cx, |hub, cx| {
                set(&mut hub.new_vault, text);
                cx.notify();
            })
        })
    }

    /// An empty vault, without a repository.
    fn local_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = &self.new_vault.local;
        let create = Button::new("create-vault")
            .accent()
            .disabled(name.trim().is_empty())
            .content(tr!("Create"))
            .on_click(cx.listener(|hub, _, _, cx| hub.create_vault(cx)));
        let field = self.vault_field("local-name", name, cx, |v, text| v.local = text).header(tr!("Workspace name"));
        let form = div().flex().flex_col().gap(px(12.0)).child(field).child(div().flex().child(create));
        let detail = tr!("Empty, and only on this PC. You can put it in a git repository later.");
        expander("local-vault", glyphs::PC1, tr!("Create a new vault"), detail, vec![form])
    }

    fn create_vault(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        match self.settings.create_vault(self.new_vault.local.trim()) {
            Ok(()) => {
                self.new_vault = NewVault::default();
                self.selected = None;
                self.questions.clear();
                self.live.clear();
                self.configure(|_| (), cx);
            }
            Err(WorkspaceError::Exists(name)) => {
                self.error = Some(tr!("There is already a workspace called “%{name}”.", name = name));
            }
            Err(error) => self.error = Some(error.to_string().into()),
        }
        cx.notify();
    }

    /// Puts the vault in `dir`, which is only on this PC, in a repository.
    fn connect_form(&self, dir: PathBuf, cx: &mut Context<Self>) -> AnyElement {
        let NewVault { target, connecting, .. } = &self.new_vault;
        let send = Button::new("connect-vault")
            .accent()
            .disabled(target.trim().is_empty() || *connecting)
            .content(if *connecting { tr!("Connecting") } else { tr!("Connect") })
            .on_click(cx.listener(move |hub, _, _, cx| hub.connect_vault(dir.clone(), cx)));
        let field = self.vault_field("vault-target", target, cx, |v, text| v.target = text);
        let field = field.header(tr!("Git repository"));
        let form = div().flex().flex_col().gap(px(12.0)).child(field).child(div().flex().child(send));
        let detail = tr!(
            "It must be empty and private: the key of the vault goes in it, so whoever can read it can decrypt the passwords."
        );
        expander("connect-vault", glyphs::SYNC, tr!("Put this vault in a git repository"), detail, vec![form])
    }

    fn connect_vault(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let remote = self.new_vault.target.trim().to_string();
        (self.new_vault.connecting, self.error) = (true, None);
        let work = cx.background_spawn(async move { connect(&remote, &dir) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.new_vault.connecting = false;
                match result {
                    Ok(()) => {
                        hub.new_vault.target.clear();
                        hub.reload(cx);
                    }
                    Err(error) => hub.error = Some(text::sync_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn new_vault(&self, cx: &mut Context<Self>) -> AnyElement {
        let new = &self.new_vault;
        let hub = cx.entity();
        let ready = !new.name.trim().is_empty() && !new.remote.trim().is_empty() && !new.cloning;
        let add = Button::new("add-vault")
            .accent()
            .disabled(!ready)
            .content(if new.cloning { tr!("Cloning") } else { tr!("Add") })
            .on_click(cx.listener(|hub, _, _, cx| hub.add_vault(cx)));
        let find = Button::new("find-remote")
            .content(tr!("Use XPipe's"))
            .disabled(new.cloning)
            .on_click(cx.listener(|hub, _, _, cx| hub.use_xpipe_remote(cx)));
        let form = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.vault_field("vault-name", &new.name, cx, |v, text| v.name = text).header(tr!("Workspace name")))
            .child(
                self.vault_field("vault-remote", &new.remote, cx, |v, text| v.remote = text)
                    .header(tr!("Git repository")),
            )
            .child(
                ToggleSwitch::new("vault-xpipe")
                    .is_on(new.xpipe)
                    .header(tr!("Also show the entries that XPipe does not sync"))
                    .on_content(tr!("Yes, read-only"))
                    .off_content(tr!("No"))
                    .on_change(move |on, _, cx| {
                        hub.update(cx, |hub, cx| {
                            hub.new_vault.xpipe = on;
                            cx.notify();
                        })
                    }),
            )
            .child(div().flex().gap(px(8.0)).child(add).child(find));
        let detail = tr!("Shellgate changes its own clone of the repository. XPipe receives the changes through git.");
        expander("new-vault", glyphs::ADD, tr!("Add a vault"), detail, vec![form])
    }

    fn use_xpipe_remote(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async { xpipe_dir().ok().and_then(|dir| remote_url(&dir)) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let remote = work.await;
            let _ = hub.update(cx, |hub, cx| {
                match remote {
                    Some(remote) => {
                        hub.new_vault.remote = remote;
                        hub.new_vault.xpipe = true;
                        if hub.new_vault.name.is_empty() {
                            hub.new_vault.name = tr!("Personal").into();
                        }
                    }
                    None => hub.error = Some(tr!("XPipe does not sync its vault with a git repository.")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add_vault(&mut self, cx: &mut Context<Self>) {
        let (name, remote) = (self.new_vault.name.trim().to_string(), self.new_vault.remote.trim().to_string());
        let dir = match self.settings.clone_dir(&remote) {
            Ok(dir) => dir,
            Err(error) => return self.error = Some(error.to_string().into()),
        };
        self.new_vault.cloning = true;
        self.error = None;
        let work = cx.background_spawn({
            let dir = dir.clone();
            async move { clone(&remote, &dir) }
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.new_vault.cloning = false;
                match result {
                    Ok(()) => {
                        let xpipe = hub.new_vault.xpipe;
                        hub.new_vault = NewVault::default();
                        hub.configure(|s| s.add_vault(&name, dir, xpipe), cx);
                    }
                    Err(error) => hub.error = Some(text::sync_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// Where the settings have a window of their own, in this order.
const GENERAL: usize = 0;
pub const VAULTS: usize = 1;
const SSH: usize = 2;
const FILES: usize = 3;
const AGENTS: usize = 4;

fn panes() -> [(SharedString, Glyph); 5] {
    [
        (tr!("General"), glyphs::SETTINGS),
        (tr!("Vaults"), glyphs::LIBRARY),
        ("SSH".into(), glyphs::PERMISSIONS),
        (tr!("Files"), glyphs::FOLDER),
        (tr!("AI agents"), glyphs::ROBOT),
    ]
}

/// The settings in a window of their own.
struct SettingsWindow {
    hub: Entity<Hub>,
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (hub, pane) = (self.hub.clone(), self.hub.read(cx).settings_pane);
        let choose = move |pane, cx: &mut App| {
            hub.update(cx, |hub, cx| {
                hub.settings_pane = pane;
                cx.notify();
            });
        };
        ui::window_panes(&panes(), pane, choose, window, cx);
        let colors = Colors::of(cx);
        let settings = self.hub.update(cx, |hub, cx| hub.settings_of([pane], colors, cx));
        let page = div().size_full().text_size(crate::ui::TEXT).text_color(colors.primary);
        page.child(ScrollViewer::new(("settings", pane)).child(div().w_full().p(px(20.0)).child(settings)))
    }
}

pub fn locale(language: Language) -> &'static str {
    match language {
        Language::English => "en",
        Language::Italian => "it",
    }
}

/// An address can contain an access token.
fn without_login(remote: &str) -> String {
    match remote.split_once("://").map(|(scheme, rest)| (scheme, rest.split_once('@'))) {
        Some((scheme, Some((_, rest)))) => format!("{scheme}://{rest}"),
        _ => remote.into(),
    }
}

fn agents_found(agents: &[String]) -> SharedString {
    match agents.len() {
        0 => tr!("No agent is running"),
        1 => tr!("One agent is running"),
        n => tr!("%{count} agents are running", count = n),
    }
}

fn agent_box(
    id: impl Into<SharedString>,
    none: SharedString,
    agents: &[String],
    chosen: Option<&String>,
    cx: &mut Context<Hub>,
    set: impl Fn(&mut Workspace, Option<String>) + 'static,
) -> ComboBox {
    let mut agents = agents.to_vec();
    // The chosen agent stays in the list even when it is not running.
    agents.extend(chosen.filter(|c| !agents.contains(c)).cloned());
    let selected = chosen.and_then(|c| agents.iter().position(|a| a == c)).map_or(0, |i| i + 1);
    let hub = cx.entity();
    ComboBox::new(id.into())
        .width(260.0)
        .accessibility_label(tr!("SSH agent"))
        .items(std::iter::once(none.to_string()).chain(agents.clone()))
        .selected_index(Some(selected))
        .on_selection_changed(move |index: Option<usize>, _: &mut Window, cx: &mut App| {
            let Some(index) = index else { return };
            let agent = index.checked_sub(1).and_then(|i| agents.get(i)).cloned();
            hub.update(cx, |hub, cx| hub.configure(|s| set(s.active_mut(), agent), cx))
        })
}

/// A setting inside an `expander`.
pub fn row(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    colors: Colors,
) -> gpui::Div {
    ui::setting_row(title.into(), detail.into(), control, colors)
}

pub fn card(
    icon: Glyph,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
) -> AnyElement {
    let (title, detail, control) = (title.into(), detail.into(), control.into_any_element());
    SettingsCard { icon: SettingsIcon::Usual(icon), title, detail, control }.into_any_element()
}

pub fn expander(
    id: &'static str,
    icon: Glyph,
    title: SharedString,
    detail: impl Into<SharedString>,
    rows: Vec<gpui::Div>,
) -> AnyElement {
    SettingsExpander { id, icon, title, detail: detail.into(), rows }.into_any_element()
}
