//! Settings of this PC: workspaces, SSH agents and window material.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AsyncApp, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, WeakEntity,
    Window, div, prelude::*, px, relative,
};
use gpui_winui::{
    Button, ComboBox, Expander, FontIcon, HorizontalAlignment, SystemBackdrop, TextBox, ToggleSwitch, WinUiRoot,
    icons::{Glyph, glyphs},
    theme::Thickness,
};
use shellgate_core::{
    Language, Logos, Settings, Terminal, Workspace, bridge_agent, clone, editors, remote_url, running_agents,
    terminals, unbridge_agent, xpipe_dir,
};

use crate::{
    hub::{Colors, Hub, page},
    text,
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

    pub fn settings_page(&self, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let sections = [
            (tr!("Workspaces and vaults"), self.workspace_settings(colors, cx)),
            (tr!("Teams"), self.team_settings(colors, cx)),
            (tr!("SSH agent"), self.ssh_settings(colors, cx)),
            (tr!("Files and projects"), self.project_settings(colors, cx)),
            (tr!("AI agents"), self.agents_settings(colors, cx)),
            (tr!("In the background"), self.background_settings(colors, cx)),
            (tr!("Appearance"), self.appearance_settings(colors, cx)),
        ];
        let sections = sections.into_iter().map(|(title, cards)| {
            let title = div().pt(px(16.0)).pb(px(4.0)).font_weight(FontWeight::SEMIBOLD).child(title);
            div().flex().flex_col().gap(px(4.0)).child(title).children(cards)
        });
        page(tr!("Settings"), None).max_w(px(1000.0)).children(self.error_bar(cx)).children(sections).into_any_element()
    }

    fn workspace_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
        let vaults = match active.vaults.is_empty() {
            true => tr!("Read-only, from the XPipe vault on this PC"),
            false => self.remotes.iter().map(|r| without_login(r)).collect::<Vec<_>>().join(", ").into(),
        };
        vec![card(glyphs::LIBRARY, tr!("Active workspace"), vaults, workspaces, colors), self.new_vault(colors, cx)]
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
        let mut cards =
            vec![card(glyphs::PERMISSIONS, tr!("Agent of the workspace"), agents_found(&agents), agent, colors)];
        if !identities.is_empty() {
            let detail = tr!("For those that do not use the one of the workspace");
            cards.push(expander(
                "identities",
                glyphs::CONTACT,
                tr!("Agents of the identities"),
                detail,
                identities,
                colors,
            ));
        }
        let bridges = self.bridges(colors, cx);
        if !bridges.is_empty() {
            let detail = tr!("WSL uses the agent of Windows, through a systemd service");
            cards.push(expander("bridges", glyphs::COMMAND_PROMPT, tr!("Agent in WSL"), detail, bridges, colors));
        }
        cards
    }

    fn background_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
            card(glyphs::REFRESH, tr!("Automatic refresh"), refreshed, refresh, colors),
            card(glyphs::HEALTH, tr!("Automatic metrics"), measured, metrics, colors),
        ]
    }

    fn appearance_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                WinUiRoot::set_backdrop(backdrop(on), window, cx);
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
                crate::menu_bar::translate(cx);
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
        let program =
            card(glyphs::COMMAND_PROMPT, tr!("Terminal"), tr!("Where the connections open"), programs, colors);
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
            card(glyphs::EDIT, tr!("Command of the terminal"), detail, line, colors)
        });
        let shared = self.shared_bar().map(IntoElement::into_any_element);
        let terminal = (self.settings.terminal == Terminal::WindowsTerminal)
            .then(|| card(glyphs::COMMAND_PROMPT, tr!("Terminal in this window"), docked, dock, colors));
        let others = [
            card(glyphs::PICTURE, tr!("Logos of the sites"), about, logos, colors),
            card(glyphs::TIME_LANGUAGE, tr!("Language"), detail, languages, colors),
            card(glyphs::COLOR, "Mica Alt", tr!("Stronger window tint"), mica, colors),
        ];
        std::iter::once(program).chain(custom).chain(terminal).chain(shared).chain(others).collect()
    }

    fn project_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
        let mut cards = vec![card(glyphs::EDIT, tr!("Editor"), tr!("For the files of other systems"), editor, colors)];
        // Only WSL gives a choice.
        if cfg!(windows) {
            cards.push(card(glyphs::FOLDER, tr!("New clones"), detail, projects, colors));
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

    fn new_vault(&self, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let new = &self.new_vault;
        let edit = |id: &'static str, value: &str, cx: &mut Context<Self>, set: fn(&mut NewVault, String)| {
            let hub = cx.entity();
            TextBox::new(id).text(value.to_string()).disabled(new.cloning).on_text_changed(move |text, _, cx| {
                let text = text.to_string();
                hub.update(cx, |hub, cx| {
                    set(&mut hub.new_vault, text);
                    cx.notify();
                })
            })
        };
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
            .child(edit("vault-name", &new.name, cx, |v, text| v.name = text).header(tr!("Workspace name")))
            .child(edit("vault-remote", &new.remote, cx, |v, text| v.remote = text).header(tr!("Git repository")))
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
        expander("new-vault", glyphs::ADD, tr!("Add a vault"), detail, vec![form], colors)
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

pub fn locale(language: Language) -> &'static str {
    match language {
        Language::English => "en",
        Language::Italian => "it",
    }
}

pub fn backdrop(mica_alt: bool) -> SystemBackdrop {
    if mica_alt { SystemBackdrop::MicaAlt } else { SystemBackdrop::Mica }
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

/// What a setting is, on as many lines as it needs.
fn about(title: impl Into<SharedString>, detail: impl Into<SharedString>, colors: Colors) -> gpui::Div {
    let detail = div().text_size(px(12.0)).text_color(colors.secondary).child(detail.into());
    div().flex_1().min_w(px(0.0)).flex().flex_col().line_height(relative(1.4)).child(title.into()).child(detail)
}

/// A setting inside an `expander`.
pub fn row(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    colors: Colors,
) -> gpui::Div {
    let control = div().flex_none().child(control);
    div().flex().items_center().gap(px(16.0)).child(about(title, detail, colors)).child(control)
}

/// The `SettingsCard` of the Windows Community Toolkit.
pub fn card(
    icon: Glyph,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    colors: Colors,
) -> AnyElement {
    card_with(FontIcon::new(icon).font_size(20.0), title, detail, control, colors)
}

/// A [`card`] whose icon can be an image.
pub fn card_with(
    icon: impl IntoElement,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    colors: Colors,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(20.0))
        .p(px(16.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(colors.stroke)
        .bg(colors.card)
        .child(icon)
        .child(row(title, detail, control, colors).flex_1().min_w(px(0.0)))
        .into_any_element()
}

/// The `SettingsExpander` of the Windows Community Toolkit.
pub fn expander(
    id: &'static str,
    icon: Glyph,
    title: SharedString,
    detail: impl Into<SharedString>,
    rows: Vec<gpui::Div>,
    colors: Colors,
) -> AnyElement {
    let header = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(20.0))
        .py(px(16.0))
        .child(FontIcon::new(icon).font_size(20.0))
        .child(about(title.clone(), detail, colors));
    let rows = rows.into_iter().enumerate().map(|(i, row)| {
        // Under the title, not under the icon.
        let row = div().pl(px(56.0)).pr(px(16.0)).py(px(12.0)).child(row);
        if i > 0 { row.border_t_1().border_color(colors.stroke) } else { row }
    });
    Expander::new(id)
        .header(header.into_any_element())
        .accessibility_label(title)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .padding(Thickness::default())
        .w_full()
        .content(div().w_full().flex().flex_col().children(rows).into_any_element())
        .into_any_element()
}
