//! Settings of this PC: workspaces, SSH agents and window material.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AsyncApp, Context, IntoElement, ParentElement, SharedString, Styled, WeakEntity, Window, div,
    prelude::*, px,
};
use gpui_winui::{
    Button, ComboBox, FontIcon, SystemBackdrop, TextBox, ToggleSwitch, WinUiRoot,
    icons::{Glyph, glyphs},
};
use shellgate_core::{
    Language, Settings, Workspace, bridge_agent, clone, editors, remote_url, running_agents, unbridge_agent, xpipe_dir,
};

use crate::{
    hub::{Colors, Hub, icon_button, page, two_lines},
    text,
};

/// Each language in its own words, so that everyone finds theirs.
const LANGUAGES: [(Language, &str); 2] = [(Language::English, "English"), (Language::Italian, "Italiano")];

/// A page of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Workspaces,
    Teams,
    Ssh,
    Projects,
    Agents,
    Appearance,
}

const SECTIONS: [Section; 6] =
    [Section::Workspaces, Section::Teams, Section::Ssh, Section::Projects, Section::Agents, Section::Appearance];

impl Section {
    fn title(self) -> SharedString {
        match self {
            Self::Workspaces => tr!("Workspaces and vaults"),
            Self::Teams => tr!("Teams"),
            Self::Ssh => tr!("SSH agent"),
            Self::Projects => tr!("Files and projects"),
            Self::Agents => tr!("AI agents"),
            Self::Appearance => tr!("Appearance"),
        }
    }

    fn detail(self) -> SharedString {
        match self {
            Self::Workspaces => tr!("The active workspace, and new vaults"),
            Self::Teams => tr!("What their identities are on this PC, and new teams"),
            Self::Ssh => tr!("Who keeps the keys, for each identity and in WSL"),
            Self::Projects => tr!("The editor, and where new clones go"),
            Self::Agents => tr!("How to connect them, and what they did"),
            Self::Appearance => tr!("Language and window tint"),
        }
    }

    fn glyph(self) -> Glyph {
        match self {
            Self::Workspaces => glyphs::LIBRARY,
            Self::Teams => glyphs::PEOPLE,
            Self::Ssh => glyphs::PERMISSIONS,
            Self::Projects => glyphs::FOLDER,
            Self::Agents => glyphs::ROBOT,
            Self::Appearance => glyphs::PERSONALIZE,
        }
    }
}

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
        let entity = cx.entity();
        let show = |section: Option<Section>| {
            let hub = entity.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                hub.update(cx, |hub, cx| {
                    hub.configuring = section;
                    cx.notify();
                })
            }
        };
        let Some(section) = self.configuring else {
            let rows = SECTIONS.map(|section| {
                let label = two_lines(section.title(), section.detail(), colors).flex_1();
                let content = div().w_full().flex().items_center().gap(px(16.0)).p(px(8.0));
                let content = content
                    .child(FontIcon::new(section.glyph()).font_size(20.0))
                    .child(label)
                    .child(FontIcon::new(glyphs::CHEVRON_RIGHT).font_size(12.0));
                let id = SharedString::from(format!("settings/{section:?}"));
                let button = Button::new(id).stretch(true).accessibility_label(section.title());
                div().flex_none().child(button.content(content.into_any_element()).on_click(show(Some(section))))
            });
            return page(tr!("Settings"), None).children(self.error_bar(cx)).children(rows).into_any_element();
        };
        let cards = match section {
            Section::Workspaces => self.workspace_settings(colors, cx),
            Section::Teams => self.team_settings(colors, cx),
            Section::Ssh => self.ssh_settings(colors, cx),
            Section::Projects => self.project_settings(colors, cx),
            Section::Agents => self.agents_settings(colors),
            Section::Appearance => self.appearance_settings(colors, cx),
        };
        let back = icon_button("settings-back", glyphs::BACK, tr!("Back to the settings")).on_click(show(None));
        let title = div().flex().items_center().gap(px(8.0)).pb(px(8.0)).child(back);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(24.0))
            .child(title.child(div().text_size(px(28.0)).child(section.title())))
            .children(self.error_bar(cx))
            .children(cards)
            .into_any_element()
    }

    fn workspace_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<gpui::Div> {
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
        vec![card(two_lines(tr!("Active workspace"), vaults, colors), workspaces, colors), self.new_vault(colors, cx)]
    }

    fn ssh_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<gpui::Div> {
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
            card(two_lines(identity.name, tr!("SSH agent of the identity"), colors), choose, colors)
        });
        let identities: Vec<gpui::Div> = identities.collect();
        let mut cards =
            vec![card(two_lines(tr!("Agent of the workspace"), agents_found(&agents), colors), agent, colors)];
        cards.extend(identities);
        cards.extend(self.bridges(colors, cx));
        cards
    }

    fn appearance_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<gpui::Div> {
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
                hub.update(cx, |hub, cx| hub.configure(|s| s.language = language, cx))
            });
        let detail = tr!("Some messages of other programs stay in English");
        vec![
            card(two_lines(tr!("Language"), detail, colors), languages, colors),
            card(two_lines("Mica Alt", tr!("Stronger window tint"), colors), mica, colors),
        ]
    }

    fn project_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<gpui::Div> {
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
        vec![
            card(two_lines(tr!("Editor"), tr!("For the files of other systems"), colors), editor, colors),
            card(two_lines(tr!("New clones"), detail, colors), projects, colors),
        ]
    }

    /// A switch for each WSL distribution that can use the agent of Windows.
    fn bridges(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let row = |distribution: &String| {
            let (hub, chosen) = (cx.entity(), distribution.clone());
            let on = self.settings.bridges.get(distribution);
            let label = tr!("Agent in %{name}", name = distribution);
            let detail = match on {
                Some(socket) => tr!("In the shells of Shellgate. Elsewhere: SSH_AUTH_SOCK=%{socket}", socket = socket),
                None => tr!("WSL uses the agent of Windows, through a systemd service"),
            };
            let switch = ToggleSwitch::new(SharedString::from(format!("bridge/{distribution}")))
                .accessibility_label(label.clone())
                .is_on(on.is_some())
                .on_content(tr!("On"))
                .off_content(tr!("Off"))
                .disabled(self.bridging)
                .on_change(move |on, _, cx| hub.update(cx, |hub, cx| hub.bridge(chosen.clone(), on, cx)));
            card(two_lines(label, detail, colors), switch, colors)
        };
        self.distributions.iter().map(row).collect()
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

    fn new_vault(&self, colors: Colors, cx: &mut Context<Self>) -> gpui::Div {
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
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(16.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .child(two_lines(
                tr!("Add a vault"),
                tr!("Shellgate changes its own clone of the repository. XPipe receives the changes through git."),
                colors,
            ))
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
            .child(div().flex().gap(px(8.0)).child(add).child(find))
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

pub fn card(label: gpui::Div, control: impl IntoElement, colors: Colors) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(16.0))
        .p(px(16.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(colors.stroke)
        .bg(colors.card)
        .child(label.flex_1())
        .child(div().flex_none().child(control))
}
