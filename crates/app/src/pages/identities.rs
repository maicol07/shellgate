//! The page of the identities: those of the user, and those that the teams ask for.

use std::mem::discriminant;

use crate::ui::{
    Button, FontIcon, Header, InfoBar, PasswordBox, Screen, SettingsCard, SettingsGroup, SettingsIcon, ToolTipExt,
    icons::{Glyph, glyphs},
};
use gpui::{AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use shellgate_core::{
    Catalog, EditError, IdentityDraft, IdentityInfo, KeyDraft, Mapped, Named, PasswordDraft, SharedState,
};

use crate::{
    hub::Hub,
    icons::IconChoice,
    pages::{
        category::Removal,
        form::{Form, Part, change, choice, pane, text_box},
    },
    widgets::{Colors, column, document, icon_button, logo},
};

pub struct IdentityForm {
    /// `None` for a new identity.
    id: Option<String>,
    draft: IdentityDraft,
    /// As it is in the vault, to go back to what cannot be written again.
    old: IdentityDraft,
    /// Where a new one can go: `None` is the vault of the user, the others are teams.
    places: Vec<Option<Named>>,
    place: usize,
    /// The keys in the vault.
    files: Vec<String>,
    /// Where 1Password has the password that the team shares, or nothing.
    reference: String,
    pub icon: IconChoice,
}

impl Part for IdentityForm {
    fn of(form: &mut Form) -> Option<&mut Self> {
        if let Form::Identity(form) = form { Some(form) } else { None }
    }
}

impl IdentityForm {
    /// `None` if there is no vault to write in.
    fn new(catalog: &Catalog) -> Option<Self> {
        let own = catalog.takes_identities().then_some(None);
        let places: Vec<_> = own.into_iter().chain(catalog.teams().into_iter().map(Some)).collect();
        let files = catalog.key_files(None);
        (!places.is_empty()).then(|| Self::of_draft(None, empty(String::new()), places, files))
    }

    fn edit(catalog: &Catalog, id: &str) -> Option<Self> {
        if let Some((team, name, reference)) = catalog.team_identity(id) {
            let form = Self::of_draft(Some(id), empty(name), vec![Some(team)], Vec::new());
            return Some(Self { reference: reference.unwrap_or_default(), ..form });
        }
        let draft = catalog.identity_draft(id)?;
        let mut files = catalog.key_files(Some(id));
        if let KeyDraft::File { file, .. } = &draft.key
            && !files.contains(file)
        {
            files.push(file.clone());
        }
        Some(Self::of_draft(Some(id), draft, Vec::new(), files))
    }

    fn of_draft(id: Option<&str>, draft: IdentityDraft, places: Vec<Option<Named>>, files: Vec<String>) -> Self {
        let (old, icon) = (draft.clone(), IconChoice::of(id));
        Self { id: id.map(Into::into), old, draft, places, place: 0, files, reference: String::new(), icon }
    }

    fn team(&self) -> Option<&Named> {
        self.places.get(self.place)?.as_ref()
    }

    /// What writes the identity in its vault.
    pub fn save(&self) -> impl FnOnce(&Catalog) -> Result<Option<String>, EditError> + Send + use<> {
        let (id, team, mut draft) = (self.id.clone(), self.team().map(|t| t.id.clone()), self.draft.clone());
        for text in [&mut draft.name, &mut draft.user] {
            *text = text.trim().into();
        }
        match &mut draft.key {
            KeyDraft::Agent(text) | KeyDraft::Manager(text) => *text = text.trim().into(),
            _ => {}
        }
        if let PasswordDraft::Manager(text) = &mut draft.password {
            *text = text.trim().into();
        }
        let reference = Some(self.reference.trim().to_string()).filter(|r| !r.is_empty());
        let icon = self.icon.chosen();
        move |c| {
            let id = match (team, id) {
                (Some(_), Some(id)) => c.set_team_reference(&id, reference.as_deref()).map(|()| id)?,
                (Some(team), None) => c.add_team_identity(&team, &draft.name, reference.as_deref())?,
                (None, id) => c.save_identity(id.as_deref(), &draft)?,
            };
            icon.map_or(Ok(()), |icon| c.set_icon(&id, icon.as_ref())).map(|()| None)
        }
    }

    fn passwords(&self) -> Vec<(PasswordDraft, SharedString)> {
        let mut out = vec![
            (PasswordDraft::None, tr!("None")),
            (PasswordDraft::Prompt, tr!("Ask every time")),
            (PasswordDraft::Vault(String::new()), tr!("In the vault, encrypted")),
            (PasswordDraft::Manager(String::new()), tr!("Password manager of XPipe")),
        ];
        out.extend((self.old.password == PasswordDraft::Other).then(|| (PasswordDraft::Other, tr!("Set in XPipe"))));
        out
    }

    fn keys(&self) -> Vec<(KeyDraft, SharedString)> {
        let mut out = vec![
            (KeyDraft::None, tr!("None")),
            (KeyDraft::Agent(String::new()), tr!("SSH agent")),
            (KeyDraft::Manager(String::new()), tr!("Agent of the password manager")),
            (KeyDraft::External, tr!("What SSH finds by itself")),
        ];
        // XPipe puts the keys in the vault: Shellgate does not send private keys to a repository.
        if let Some(file) = self.files.first() {
            let key = KeyDraft::File { file: file.clone(), passphrase: String::new() };
            out.push((key, tr!("Key file in the vault")));
        }
        out.extend((self.old.key == KeyDraft::Other).then(|| (KeyDraft::Other, tr!("Set in XPipe"))));
        out
    }

    pub fn render(&self, error: Option<InfoBar>, cx: &mut Context<Hub>) -> AnyElement {
        let title = if self.id.is_some() { tr!("Edit identity") } else { tr!("New identity") };
        let control = |name: &str| {
            SharedString::from(format!("identity/{}/{name}", self.id.as_deref().unwrap_or_default())).into()
        };
        let mut form = pane(title, error);
        if self.places.len() > 1 {
            let names = self.places.iter().map(|p| match p {
                None => tr!("My vault").to_string(),
                Some(team) => tr!("Team %{name}", name = team.name).into(),
            });
            let set = |form: &mut Self, index| form.place = index;
            form = form.child(choice(control("place"), tr!("Where"), names.collect(), Some(self.place), cx, set));
        }
        let name = text_box(control("name"), tr!("Name"), &self.draft.name, cx, |form: &mut Self, text| {
            form.draft.name = text;
        });
        if self.team().is_some() {
            // The id comes from the name: another name would be another identity.
            form = match self.id {
                Some(_) => form.child(div().font_weight(FontWeight::SEMIBOLD).child(self.draft.name.clone())),
                None => form
                    .child(name.description(tr!("Everyone chooses on their own PC which user and which key it is."))),
            };
            let label = tr!("Password in 1Password (optional)");
            let set = |form: &mut Self, text| form.reference = text;
            let reference = text_box(control("reference"), label, &self.reference, cx, set);
            let about = tr!(
                "A reference like op://vault/item/field, never the password. Whoever can read the repository of the team sees it. Everyone approves it on their own PC before it is used."
            );
            return form.child(reference.description(about)).into_any_element();
        }
        let user = text_box(control("user"), tr!("User"), &self.draft.user, cx, |form: &mut Self, text| {
            form.draft.user = text;
        });
        let passwords = self.passwords();
        let selected = passwords.iter().position(|(p, _)| discriminant(p) == discriminant(&self.draft.password));
        let names = passwords.into_iter().map(|(_, name)| name.to_string()).collect();
        let password = choice(control("password"), tr!("Password"), names, selected, cx, |form: &mut Self, index| {
            let Some((chosen, _)) = form.passwords().into_iter().nth(index) else { return };
            let is_old = discriminant(&chosen) == discriminant(&form.old.password);
            form.draft.password = if is_old { form.old.password.clone() } else { chosen };
        });
        form = form.child(name).child(user).child(password).children(self.password_detail(&control, cx));
        let keys = self.keys();
        let selected = keys.iter().position(|(k, _)| discriminant(k) == discriminant(&self.draft.key));
        let names = keys.into_iter().map(|(_, name)| name.to_string()).collect();
        let key = choice(control("key"), tr!("SSH key"), names, selected, cx, |form: &mut Self, index| {
            let Some((chosen, _)) = form.keys().into_iter().nth(index) else { return };
            let is_old = discriminant(&chosen) == discriminant(&form.old.key);
            form.draft.key = if is_old { form.old.key.clone() } else { chosen };
        });
        form.child(key).children(self.key_detail(&control, cx)).into_any_element()
    }

    fn password_detail(&self, control: &dyn Fn(&str) -> gpui::ElementId, cx: &mut Context<Hub>) -> Option<AnyElement> {
        match &self.draft.password {
            PasswordDraft::Vault(text) => {
                let is_there = matches!(self.old.password, PasswordDraft::Vault(_));
                let about = if is_there { tr!("Leave empty to keep the one in the vault.") } else { "".into() };
                let set = |form: &mut Self, text| form.draft.password = PasswordDraft::Vault(text);
                Some(
                    secret(control("secret"), tr!("New password"), text, cx, set).description(about).into_any_element(),
                )
            }
            PasswordDraft::Manager(key) => {
                let set = |form: &mut Self, text| form.draft.password = PasswordDraft::Manager(text);
                let about = tr!(
                    "Only XPipe uses it. Shellgate asks for the password, or uses the one chosen on this PC with “shellgate password”."
                );
                let entry = text_box(control("entry"), tr!("Entry of the password manager"), key, cx, set);
                Some(entry.description(about).into_any_element())
            }
            PasswordDraft::None | PasswordDraft::Prompt | PasswordDraft::Other => None,
        }
    }

    fn key_detail(&self, control: &dyn Fn(&str) -> gpui::ElementId, cx: &mut Context<Hub>) -> Option<AnyElement> {
        match &self.draft.key {
            KeyDraft::Agent(key) => {
                let set = |form: &mut Self, text| form.draft.key = KeyDraft::Agent(text);
                let about = tr!("To use only this key of the agent. It may be empty.");
                let public = text_box(control("public"), tr!("Public key"), key, cx, set);
                Some(public.description(about).into_any_element())
            }
            KeyDraft::Manager(name) => {
                let set = |form: &mut Self, text| form.draft.key = KeyDraft::Manager(text);
                Some(text_box(control("key-name"), tr!("Key name"), name, cx, set).into_any_element())
            }
            KeyDraft::File { file, passphrase } => {
                let selected = self.files.iter().position(|f| f == file);
                let set = |form: &mut Self, index: usize| {
                    if let (Some(chosen), KeyDraft::File { file, .. }) = (form.files.get(index), &mut form.draft.key) {
                        file.clone_from(chosen);
                    }
                };
                let files = choice(control("file"), tr!("Key file"), self.files.clone(), selected, cx, set);
                let set = |form: &mut Self, text| {
                    if let KeyDraft::File { passphrase, .. } = &mut form.draft.key {
                        *passphrase = text;
                    }
                };
                let is_same = matches!(&self.old.key, KeyDraft::File { file: old, .. } if old == file);
                let about = if is_same {
                    tr!("Leave empty to keep the one in the vault.")
                } else {
                    tr!("Leave empty if the key has none.")
                };
                let passphrase =
                    secret(control("passphrase"), tr!("Passphrase"), passphrase, cx, set).description(about);
                Some(div().flex().flex_col().gap(px(16.0)).child(files).child(passphrase).into_any_element())
            }
            KeyDraft::None | KeyDraft::External | KeyDraft::Other => None,
        }
    }
}

fn empty(name: String) -> IdentityDraft {
    IdentityDraft { name, user: String::new(), password: PasswordDraft::None, key: KeyDraft::None }
}

fn secret(
    id: gpui::ElementId,
    label: SharedString,
    value: &str,
    cx: &mut Context<Hub>,
    set: fn(&mut IdentityForm, String),
) -> PasswordBox {
    let hub = cx.entity();
    PasswordBox::new(id).header(label).password(value.to_string()).on_password_changed(move |text, _, cx| {
        let text = text.to_string();
        change(&hub, cx, |form| set(form, text));
    })
}

/// A button of a line: each needs its own id.
fn line_button(id: String, glyph: Glyph, label: SharedString) -> Button {
    let icon = FontIcon::new(glyph).font_size(16.0).into_any_element();
    Button::new(SharedString::from(id)).subtle().accessibility_label(label).content(icon)
}

fn used_by(users: &[String]) -> SharedString {
    match users {
        [] => tr!("Not used"),
        _ => tr!("Used by: %{names}", names = users.join(", ")),
    }
}

fn edit_button(identity: &Named, cx: &mut Context<Hub>) -> impl IntoElement + use<> {
    let (id, label) = (identity.id.clone(), tr!("Edit %{name}", name = identity.name));
    line_button(format!("edit/{id}"), glyphs::EDIT, label.clone())
        .on_click(cx.listener(move |hub, _, _, cx| {
            hub.pane.keep();
            hub.error = None;
            hub.form =
                hub.catalog.as_ref().and_then(|c| IdentityForm::edit(c, &id)).map(|f| Form::Identity(Box::new(f)));
            cx.notify();
        }))
        .tool_tip(SharedString::from(format!("edit-tip/{}", identity.id)), label)
}

fn delete_button(
    identity: &Named,
    removal: fn(Named) -> Removal,
    is_used: bool,
    cx: &mut Context<Hub>,
) -> impl IntoElement + use<> {
    let (removed, label) = (identity.clone(), tr!("Delete %{name}", name = identity.name));
    line_button(format!("delete/{}", identity.id), glyphs::DELETE, label.clone())
        .disabled(is_used)
        .on_click(cx.listener(move |hub, _, _, cx| {
            hub.removing = Some(removal(removed.clone()));
            cx.notify();
        }))
        .tool_tip(SharedString::from(format!("delete-tip/{}", identity.id)), label)
}

impl Hub {
    fn identity_icon(&self, id: &str, usual: Glyph) -> AnyElement {
        match self.icons.get(id) {
            Some(icon) => logo(icon, 20.0).into_any_element(),
            None => FontIcon::new(usual).font_size(20.0).into_any_element(),
        }
    }

    pub fn identities_page(&self, colors: Colors, cx: &mut Context<Self>) -> Screen {
        let new = icon_button("new-identity", glyphs::ADD, tr!("New identity"));
        let new = new.on_click(cx.listener(|hub, _, _, cx| {
            hub.pane.keep();
            hub.error = None;
            hub.form = hub.catalog.as_ref().and_then(|c| IdentityForm::new(c)).map(|f| Form::Identity(Box::new(f)));
            cx.notify();
        }));
        let catalog = self.catalog.as_deref();
        let can_add = catalog.is_some_and(|c| c.takes_identities() || !c.teams().is_empty());
        let header = Header {
            title: tr!("Identities"),
            actions: can_add.then(|| new.into_any_element()).into_iter().collect(),
            ..Default::default()
        };
        let mut out = column();
        // The form shows its own errors.
        if self.form.is_none() {
            out = out.children(self.error_bar(cx));
        }
        let about = tr!("A user, a password and a key that several connections share.");
        out = out.child(div().text_color(colors.secondary).child(about));
        let Some(catalog) = catalog else { return document("identities", Some(1000.0), header, out) };
        let list = catalog.identity_list();
        if list.is_empty() {
            out = out.child(div().py(px(12.0)).child(tr!("The vault has no identities.")));
        }
        let cards: Vec<_> = list.into_iter().map(|identity| self.identity_card(identity, cx)).collect();
        out = out.children((!cards.is_empty()).then_some(SettingsGroup { title: None, cards }));
        let teams = catalog.team_identities();
        let mut cards = Vec::new();
        for (identity, mapped) in teams {
            let mapped = match mapped {
                None => tr!("To choose: its connections cannot be opened yet"),
                Some(Mapped::User(user)) => tr!("The user %{name}", name = user),
                Some(Mapped::Identity(id)) => catalog.name(id).into(),
            };
            let users = catalog.team_identity_users(&identity.id);
            let mut details = vec![mapped];
            let shared = catalog.shared_password(&identity.id);
            details.extend(shared.as_ref().map(|shared| match shared.state {
                SharedState::New => tr!("Password shared, to approve"),
                SharedState::Approved => tr!("Password shared"),
                SharedState::NewSystems => tr!("Password shared, to approve for new systems"),
                SharedState::Other => tr!("Password shared, but this PC uses another one"),
            }));
            details.push(used_by(&users));
            let password = shared.and_then(|shared| self.shared_password_button(&identity, shared, cx));
            let edit = catalog.team_identity(&identity.id).map(|_| edit_button(&identity, cx));
            let delete = delete_button(&identity, Removal::TeamIdentity, !users.is_empty(), cx);
            let (name, icon) = (identity.name.clone(), self.identity_icon(&identity.id, glyphs::PEOPLE));
            let id = format!("identity/{}", identity.id).into();
            let choose = self.choose_button(id, identity, cx);
            let buttons = div().flex().gap(px(4.0)).children(password).child(choose).children(edit).child(delete);
            let detail = details.join(" · ").into();
            let control = buttons.into_any_element();
            cards.push(
                SettingsCard { icon: SettingsIcon::Own(icon), title: name.into(), detail, control }.into_any_element(),
            );
        }
        let title = Some(tr!("Identities of the teams"));
        let teams = (!cards.is_empty()).then_some(SettingsGroup { title, cards });
        document("identities", Some(1000.0), header, out.children(teams))
    }

    fn identity_card(&self, identity: IdentityInfo, cx: &mut Context<Self>) -> AnyElement {
        let IdentityInfo { id, name, user, has_password, has_key, supported, editable, users } = identity;
        let mut details = Vec::new();
        if supported {
            details.push(if user.is_empty() { tr!("No user") } else { user.into() });
            details.extend(has_password.then(|| tr!("Password")));
            details.extend(has_key.then(|| tr!("SSH key")));
        } else {
            details.push(tr!("A group of identities, which only XPipe uses"));
        }
        details.push(used_by(&users));
        if !editable {
            details.push(tr!("Read-only"));
        }
        let detail = details.join(" · ");
        let buttons = editable.then(|| {
            let identity = Named { id: id.clone(), name: name.clone() };
            let edit = edit_button(&identity, cx);
            let delete = delete_button(&identity, Removal::Identity, !users.is_empty(), cx);
            div().flex().gap(px(4.0)).child(edit).child(delete)
        });
        let icon = SettingsIcon::Own(self.identity_icon(&id, glyphs::CONTACT));
        let control = div().children(buttons).into_any_element();
        SettingsCard { icon, title: name.into(), detail: detail.into(), control }.into_any_element()
    }
}
