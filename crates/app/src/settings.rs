//! Settings of this PC: workspaces, SSH agents and window material.

use std::rc::Rc;

use gpui::{App, AsyncApp, Context, IntoElement, ParentElement, Styled, WeakEntity, Window, div, prelude::*, px};
use gpui_winui::{Button, ComboBox, SystemBackdrop, TextBox, ToggleSwitch, WinUiRoot};
use shellgate_core::{Settings, Workspace, clone, remote_url, running_agents, xpipe_dir};

use crate::{
    hub::{Colors, Hub, page, two_lines},
    text,
};

const OPENSSH: &str = "Predefinito di OpenSSH";
const INHERITED: &str = "Quello del workspace";

#[derive(Default)]
pub struct NewVault {
    name: String,
    remote: String,
    xpipe: bool,
    cloning: bool,
}

impl Hub {
    /// Saves a change of the settings, and shows the connections again.
    fn configure(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        match self.settings.save() {
            Ok(()) => self.reload(cx),
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }

    pub fn settings_page(&self, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = self.settings.active();
        let names: Vec<String> = self.settings.workspaces.iter().map(|w| w.name.clone()).collect();
        let hub = cx.entity();
        let workspaces = ComboBox::new("workspace")
            .width(260.0)
            .accessibility_label("Workspace attivo")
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
            true => "Sola lettura, dal vault di XPipe su questo PC".to_string(),
            false => self.remotes.iter().map(|r| without_login(r)).collect::<Vec<_>>().join(", "),
        };
        let agents = Rc::new(running_agents());
        let agent = agent_box("agent", OPENSSH, &agents, active.agent.as_ref(), cx, |workspace, agent| {
            workspace.agent = agent;
        });
        let identities = self.catalog.as_ref().map(|c| c.identities()).unwrap_or_default();
        let identities = identities.into_iter().map(|identity| {
            let chosen = active.agents.get(&identity.id);
            let id = format!("agent/{}", identity.id);
            let choose = agent_box(id, INHERITED, &agents, chosen, cx, move |workspace, agent| {
                match agent {
                    Some(agent) => workspace.agents.insert(identity.id.clone(), agent),
                    None => workspace.agents.remove(&identity.id),
                };
            });
            card(two_lines(identity.name, "Agente SSH dell'identità".into(), colors), choose, colors)
        });
        let identities: Vec<gpui::Div> = identities.collect();
        let hub = cx.entity();
        let mica = ToggleSwitch::new("mica")
            .is_on(self.settings.mica_alt)
            .on_content("Attivo")
            .off_content("Non attivo")
            .accessibility_label("Mica Alt")
            .on_change(move |on, window, cx| {
                WinUiRoot::set_backdrop(backdrop(on), window, cx);
                hub.update(cx, |hub, cx| hub.configure(|s| s.mica_alt = on, cx))
            });
        page("Impostazioni", None)
            .children(self.error_bar(cx))
            .child(section("Workspace"))
            .child(card(two_lines("Workspace attivo".into(), vaults, colors), workspaces, colors))
            .child(self.new_vault(colors, cx))
            .child(section("Agente SSH"))
            .child(card(two_lines("Agente del workspace".into(), agents_found(&agents), colors), agent, colors))
            .children(identities)
            .child(section("Aspetto"))
            .child(card(two_lines("Mica Alt".into(), "Tinta della finestra più marcata".into(), colors), mica, colors))
    }

    fn new_vault(&self, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
            .content(if new.cloning { "Clonazione in corso" } else { "Aggiungi" })
            .on_click(cx.listener(|hub, _, _, cx| hub.add_vault(cx)));
        let find = Button::new("find-remote")
            .content("Usa quello di XPipe")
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
                "Aggiungi un vault".into(),
                "Shellgate modifica un proprio clone del repository. XPipe riceve le modifiche tramite git.".into(),
                colors,
            ))
            .child(edit("vault-name", &new.name, cx, |v, text| v.name = text).header("Nome del workspace"))
            .child(edit("vault-remote", &new.remote, cx, |v, text| v.remote = text).header("Repository git"))
            .child(
                ToggleSwitch::new("vault-xpipe")
                    .is_on(new.xpipe)
                    .header("Mostra anche le voci che XPipe non sincronizza")
                    .on_content("Sì, in sola lettura")
                    .off_content("No")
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
                            hub.new_vault.name = "Personale".into();
                        }
                    }
                    None => hub.error = Some("XPipe non sincronizza il vault con un repository git.".into()),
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
            Err(error) => return self.error = Some(error.to_string()),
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

fn agents_found(agents: &[String]) -> String {
    match agents.len() {
        0 => "Nessun agente in ascolto".into(),
        1 => "Un agente in ascolto".into(),
        n => format!("{n} agenti in ascolto"),
    }
}

fn agent_box(
    id: impl Into<gpui::SharedString>,
    none: &'static str,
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
        .accessibility_label("Agente SSH")
        .items(std::iter::once(none.to_string()).chain(agents.clone()))
        .selected_index(Some(selected))
        .on_selection_changed(move |index: Option<usize>, _: &mut Window, cx: &mut App| {
            let Some(index) = index else { return };
            let agent = index.checked_sub(1).and_then(|i| agents.get(i)).cloned();
            hub.update(cx, |hub, cx| hub.configure(|s| set(s.active_mut(), agent), cx))
        })
}

fn section(title: &'static str) -> impl IntoElement {
    div().pt(px(16.0)).pb(px(4.0)).child(title)
}

fn card(label: gpui::Div, control: impl IntoElement, colors: Colors) -> gpui::Div {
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
