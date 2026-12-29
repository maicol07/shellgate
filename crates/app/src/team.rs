//! What is shared with a team, and what its identities are on this PC.

use std::sync::Arc;

use gpui::{
    AnyElement, AsyncApp, Context, IntoElement, ParentElement, SharedString, Styled, WeakEntity, div, prelude::*, px,
};
use gpui_winui::{
    Button, ComboBox, ContentDialog, ContentDialogButton, ContentDialogResult, ScrollViewer, TextBox, icons::glyphs,
    paint::hsla,
};
use shellgate_core::{Item, Mapped, Named, Publication, create_team};

use crate::{
    hub::{Colors, Hub, IconButton, icon_button, two_lines},
    settings::{expander, row},
    text,
};

#[derive(Default)]
pub struct Teams {
    sharing: Option<Sharing>,
    choosing: Option<Choosing>,
    name: String,
    remote: String,
    creating: bool,
}

/// A connection that waits for the user to read the preview.
struct Sharing {
    id: String,
    name: String,
    teams: Vec<Named>,
    chosen: usize,
    preview: Result<Arc<Publication>, SharedString>,
}

/// The answer to what an identity is on this PC.
struct Choosing {
    identity: Named,
    /// The personal ones. The first line of the list is a user name.
    known: Vec<Named>,
    chosen: usize,
    user: String,
}

impl Choosing {
    fn mapped(&self) -> Option<Mapped> {
        match self.chosen.checked_sub(1) {
            Some(index) => Some(Mapped::Identity(self.known.get(index)?.id.clone())),
            None => Some(self.user.trim()).filter(|u| !u.is_empty()).map(|u| Mapped::User(u.into())),
        }
    }
}

impl Hub {
    pub fn share_button(&self, item: &Item, cx: &mut Context<Self>) -> Option<IconButton> {
        let catalog = self.catalog.as_ref().filter(|c| c.is_shareable(&item.id) && !c.teams().is_empty())?;
        let (teams, item) = (catalog.teams(), item.clone());
        Some(icon_button("share", glyphs::SHARE, tr!("Share with a team")).on_click(cx.listener(
            move |hub, _, _, cx| {
                hub.teams.sharing = hub.preview(&item.id, &item.name, teams.clone(), 0);
                cx.notify();
            },
        )))
    }

    fn preview(&self, id: &str, name: &str, teams: Vec<Named>, chosen: usize) -> Option<Sharing> {
        let publication = self.catalog.as_ref()?.publication(id, &teams.get(chosen)?.id);
        let preview = publication.map(Arc::new).map_err(|e| text::team_error(&e));
        Some(Sharing { id: id.into(), name: name.into(), teams, chosen, preview })
    }

    /// Shows exactly what the team will see, before anything is written.
    pub fn share_dialog(&self, colors: Colors, cx: &mut Context<Self>) -> ContentDialog {
        let sharing = self.teams.sharing.as_ref();
        let mut content = div().w_full().flex().flex_col().gap(px(12.0));
        if let Some(Sharing { teams, chosen, preview, .. }) = sharing {
            let hub = cx.entity();
            let team = ComboBox::new("share-team")
                .width(300.0)
                .header(tr!("Team"))
                .items(teams.iter().map(|t| t.name.clone()))
                .selected_index(Some(*chosen))
                .on_selection_changed(move |index, _, cx| {
                    hub.update(cx, |hub, cx| {
                        if let (Some(index), Some(old)) = (index, hub.teams.sharing.take()) {
                            hub.teams.sharing = hub.preview(&old.id, &old.name, old.teams, index);
                        }
                        cx.notify();
                    })
                });
            content = content.child(team);
            content = match preview {
                Err(error) => content.child(div().text_color(hsla(colors.critical)).child(error.clone())),
                Ok(publication) => {
                    let about = tr!("Everyone who can read the repository of the team will see only this:");
                    let list = div().flex().flex_col().gap(px(12.0)).children(parts(publication, colors));
                    let height = (publication.parts.len() as f32 * 170.0).min(320.0);
                    let list = ScrollViewer::new("share-preview").size_full().child(list);
                    content.child(about).child(div().h(px(height)).child(list))
                }
            };
        }
        let hub = cx.entity();
        ContentDialog::new("share")
            .open(sharing.is_some())
            .title(tr!("Share “%{name}”?", name = sharing.map(|s| s.name.as_str()).unwrap_or_default()))
            .content(content.into_any_element())
            .primary_button_text(tr!("Share"))
            .primary_button_enabled(sharing.is_some_and(|s| s.preview.is_ok()))
            .close_button_text(tr!("Cancel"))
            .default_button(ContentDialogButton::Close)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    let sharing = hub.teams.sharing.take().filter(|_| result == ContentDialogResult::Primary);
                    if let Some(Sharing { id, preview: Ok(publication), .. }) = sharing {
                        hub.configure(|s| s.active_mut().map(&publication), cx);
                        hub.change(move |_| publication.publish().map(|()| Some(id)), text::edit_error, cx);
                    }
                    cx.notify();
                })
            })
    }

    /// For a connection that waits for an identity.
    pub fn identity_button(&self, item: &Item, cx: &mut Context<Self>) -> Option<Button> {
        let identity = self.catalog.as_ref()?.missing_identity(&item.id)?;
        Some(self.choose_button("missing-identity".into(), identity, cx).accent())
    }

    fn choose_button(&self, id: SharedString, identity: Named, cx: &mut Context<Self>) -> Button {
        Button::new(id)
            .content(tr!("Choose the identity"))
            .accessibility_label(tr!("Choose %{name}", name = identity.name))
            .on_click(cx.listener(move |hub, _, _, cx| {
                let known = hub.catalog.as_ref().map(|c| c.personal_logins()).unwrap_or_default();
                let mut choosing = Choosing { identity: identity.clone(), known, chosen: 0, user: String::new() };
                match hub.settings.active().identities.get(&identity.id) {
                    Some(Mapped::User(user)) => choosing.user.clone_from(user),
                    Some(Mapped::Identity(id)) => {
                        choosing.chosen = choosing.known.iter().position(|n| n.id == *id).map_or(0, |i| i + 1);
                    }
                    None => {}
                }
                hub.teams.choosing = Some(choosing);
                cx.notify();
            }))
    }

    pub fn identity_dialog(&self, colors: Colors, cx: &mut Context<Self>) -> ContentDialog {
        let choosing = self.teams.choosing.as_ref();
        let mut content = div().w_full().flex().flex_col().gap(px(12.0));
        if let Some(Choosing { known, chosen, user, .. }) = choosing {
            let hub = cx.entity();
            let names =
                std::iter::once(tr!("Only a user name").to_string()).chain(known.iter().map(|n| n.name.clone()));
            let list = ComboBox::new("own-identity")
                .width(300.0)
                .header(tr!("On this PC it is"))
                .items(names)
                .selected_index(Some(*chosen))
                .on_selection_changed(move |index, _, cx| {
                    hub.update(cx, |hub, cx| {
                        if let (Some(index), Some(choosing)) = (index, &mut hub.teams.choosing) {
                            choosing.chosen = index;
                        }
                        cx.notify();
                    })
                });
            content = content.child(list);
            if *chosen == 0 {
                let hub = cx.entity();
                content =
                    content.child(TextBox::new("own-user").header(tr!("User")).text(user.clone()).on_text_changed(
                        move |text, _, cx| {
                            let text = text.to_string();
                            hub.update(cx, |hub, cx| {
                                if let Some(choosing) = &mut hub.teams.choosing {
                                    choosing.user = text;
                                }
                                cx.notify();
                            })
                        },
                    ));
            }
            let about = match chosen {
                0 => tr!("With the keys of the SSH agent. The team does not see this choice."),
                _ => tr!("Its user name and its key, never its password. The team does not see this choice."),
            };
            content = content.child(div().text_color(colors.secondary).child(about));
        }
        let hub = cx.entity();
        ContentDialog::new("choose-identity")
            .open(choosing.is_some())
            .title(choosing.map(|c| c.identity.name.clone()).unwrap_or_default())
            .content(content.into_any_element())
            .primary_button_text(tr!("Save"))
            .primary_button_enabled(choosing.is_some_and(|c| c.mapped().is_some()))
            .close_button_text(tr!("Cancel"))
            .default_button(ContentDialogButton::Primary)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    let choosing = hub.teams.choosing.take().filter(|_| result == ContentDialogResult::Primary);
                    if let Some((mapped, choosing)) = choosing.and_then(|c| Some((c.mapped()?, c))) {
                        hub.configure(|s| drop(s.active_mut().identities.insert(choosing.identity.id, mapped)), cx);
                    }
                    cx.notify();
                })
            })
    }

    pub fn team_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut identities = Vec::new();
        if let Some(catalog) = &self.catalog {
            for (identity, mapped) in catalog.team_identities() {
                let detail = match mapped {
                    None => tr!("To choose: its connections cannot be opened yet"),
                    Some(Mapped::User(user)) => tr!("The user %{name}", name = user),
                    Some(Mapped::Identity(id)) => catalog.name(id).into(),
                };
                let (name, id) = (identity.name.clone(), format!("identity/{}", identity.id).into());
                identities.push(row(name, detail, self.choose_button(id, identity, cx), colors));
            }
        }
        let mut cards = Vec::new();
        if !identities.is_empty() {
            let detail = tr!("What they are on this PC");
            let title = tr!("Identities of the teams");
            cards.push(expander("team-identities", glyphs::CONTACT, title, detail, identities, colors));
        }
        cards.push(self.new_team(colors, cx));
        cards
    }

    fn new_team(&self, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let Teams { name, remote, creating, .. } = &self.teams;
        let edit = |id: &'static str, value: &str, cx: &mut Context<Self>, set: fn(&mut Teams, String)| {
            let hub = cx.entity();
            TextBox::new(id).text(value.to_string()).disabled(*creating).on_text_changed(move |text, _, cx| {
                let text = text.to_string();
                hub.update(cx, |hub, cx| {
                    set(&mut hub.teams, text);
                    cx.notify();
                })
            })
        };
        let create = Button::new("create-team")
            .accent()
            .disabled(name.trim().is_empty() || remote.trim().is_empty() || *creating)
            .content(if *creating { tr!("Creating") } else { tr!("Create") })
            .on_click(cx.listener(|hub, _, _, cx| hub.create_team(cx)));
        let about = tr!("In a git repository without a vault. Then share the connections one at a time: \
                     no key and no password goes in it. To join a team, add its repository as a vault.");
        let form = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(edit("team-name", name, cx, |t, text| t.name = text).header(tr!("Name")))
            .child(edit("team-remote", remote, cx, |t, text| t.remote = text).header(tr!("Git repository")))
            .child(div().flex().child(create));
        expander("new-team", glyphs::PEOPLE, tr!("Create a team"), about, vec![form], colors)
    }

    fn create_team(&mut self, cx: &mut Context<Self>) {
        let (name, remote) = (self.teams.name.trim().to_string(), self.teams.remote.trim().to_string());
        let dir = match self.settings.clone_dir(&remote) {
            Ok(dir) => dir,
            Err(error) => return self.error = Some(error.to_string().into()),
        };
        (self.teams.creating, self.error) = (true, None);
        let workspace = self.settings.active().name.clone();
        let work = cx.background_spawn(async move { create_team(&name, &remote, &dir).map(|()| dir) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.teams.creating = false;
                match result {
                    Ok(dir) => {
                        hub.teams = Teams::default();
                        hub.configure(|s| s.add_vault(&workspace, dir, false), cx);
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

fn parts(publication: &Publication, colors: Colors) -> impl Iterator<Item = gpui::Div> {
    publication.parts.iter().map(move |part| {
        let state = if part.is_new { tr!("New") } else { tr!("Already shared: it will be updated") };
        let line = |label: SharedString, value: String| {
            let label = div().w(px(150.0)).flex_none().text_color(colors.secondary).child(label);
            div().flex().gap(px(8.0)).child(label).child(div().flex_1().min_w(px(0.0)).child(value))
        };
        let lines = part.lines().into_iter().map(|(label, value)| line(tr!(label), value));
        let left_out: Vec<String> = part.left_out.iter().map(|what| tr!(*what).to_string()).collect();
        let left_out = (!left_out.is_empty()).then(|| line(tr!("Left out"), left_out.join(", ")));
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(two_lines(part.draft.name.clone(), state, colors))
            .children(lines)
            .children(left_out)
    })
}
