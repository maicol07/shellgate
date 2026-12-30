//! The identities of the vault, and those that the teams ask for.

use shellgate_core::{IdentityDraft, IdentityInfo, KeyDraft, Mapped, Named, PasswordDraft, SharedState};

use super::{
    App,
    dialog::{Field, Form, NEVER, Row},
    ui::Command,
};

// The fields of the form.
const NAME: usize = 0;
const USER: usize = 1;
const PASSWORD: usize = 2;
const SECRET: usize = 3;
const ENTRY: usize = 4;
const KEY: usize = 5;
const PUBLIC: usize = 6;
const KEY_NAME: usize = 7;
const FILE: usize = 8;
const PASSPHRASE: usize = 9;
/// The place of the key files among the kinds of key, when the vault has some.
const FILES: usize = 4;

fn used_by(users: &[String]) -> String {
    if users.is_empty() { "not used".into() } else { format!("used by {}", users.join(", ")) }
}

fn about(identity: &IdentityInfo) -> String {
    let mut details = Vec::new();
    if identity.supported {
        details.push(if identity.user.is_empty() { "no user".into() } else { identity.user.clone() });
        details.extend(identity.has_password.then(|| "password".into()));
        details.extend(identity.has_key.then(|| "SSH key".into()));
    } else {
        details.push("a group, which only XPipe uses".into());
    }
    details.push(used_by(&identity.users));
    details.extend((!identity.editable).then(|| "read-only".into()));
    details.join(" · ")
}

/// The files that can be chosen: XPipe puts the private keys in the vault, Shellgate never does.
fn with_present(mut files: Vec<String>, draft: &IdentityDraft) -> Vec<String> {
    if let KeyDraft::File { file, .. } = &draft.key
        && !files.contains(file)
    {
        files.push(file.clone());
    }
    files
}

fn fields(draft: &IdentityDraft, files: &[String]) -> Vec<Field> {
    let mut passwords = vec!["None", "Ask every time", "In the vault, encrypted", "Password manager of XPipe"];
    let (password, entry) = match &draft.password {
        PasswordDraft::None => (0, ""),
        PasswordDraft::Prompt => (1, ""),
        PasswordDraft::Vault(_) => (2, ""),
        PasswordDraft::Manager(entry) => (3, entry.as_str()),
        PasswordDraft::Other => {
            passwords.push("Set in XPipe");
            (4, "")
        }
    };
    let mut keys = vec!["None", "SSH agent", "Agent of the password manager", "What SSH finds by itself"];
    keys.extend((!files.is_empty()).then_some("Key file in the vault"));
    let (mut public, mut key_name, mut file) = ("", "", 0);
    let key = match &draft.key {
        KeyDraft::None => 0,
        KeyDraft::Agent(key) => {
            public = key;
            1
        }
        KeyDraft::Manager(name) => {
            key_name = name;
            2
        }
        KeyDraft::External => 3,
        KeyDraft::File { file: present, .. } => {
            file = files.iter().position(|f| f == present).unwrap_or(0);
            FILES
        }
        KeyDraft::Other => {
            keys.push("Set in XPipe");
            keys.len() - 1
        }
    };
    let names = |names: Vec<&str>| names.into_iter().map(String::from).collect();
    let when = |only, field: Field| Field { only: Some(only), ..field };
    let with_hint = |hint: &str, field: Field| Field { hint: hint.into(), ..field };
    let for_file = if files.is_empty() { NEVER } else { (KEY, FILES) };
    vec![
        Field::text("Name", &draft.name, ""),
        Field::text("User", &draft.user, "It may be empty"),
        Field::choice("Password", names(passwords), password),
        when((PASSWORD, 2), with_hint("Leave empty to keep the one in the vault", Field::secret("New password"))),
        when((PASSWORD, 3), Field::text("Entry of the password manager", entry, "Only XPipe uses it")),
        Field::choice("SSH key", names(keys), key),
        when((KEY, 1), Field::text("Public key", public, "To use only this key of the agent. It may be empty")),
        when((KEY, 2), Field::text("Key name", key_name, "")),
        when(for_file, Field::choice("Key file", files.to_vec(), file)),
        when(for_file, with_hint("Leave empty to keep the present one, or for none", Field::secret("Passphrase"))),
    ]
}

/// What the user has written. The kinds that only XPipe knows stay as they are.
fn finished(form: &[Field], files: &[String]) -> IdentityDraft {
    let text = |index: usize| form[index].value().trim().to_string();
    IdentityDraft {
        name: text(NAME),
        user: text(USER),
        password: match form[PASSWORD].index() {
            0 => PasswordDraft::None,
            1 => PasswordDraft::Prompt,
            2 => PasswordDraft::Vault(form[SECRET].value()),
            3 => PasswordDraft::Manager(text(ENTRY)),
            _ => PasswordDraft::Other,
        },
        key: match form[KEY].index() {
            0 => KeyDraft::None,
            1 => KeyDraft::Agent(text(PUBLIC)),
            2 => KeyDraft::Manager(text(KEY_NAME)),
            3 => KeyDraft::External,
            FILES if !files.is_empty() => {
                KeyDraft::File { file: files[form[FILE].index()].clone(), passphrase: form[PASSPHRASE].value() }
            }
            _ => KeyDraft::Other,
        },
    }
}

impl App {
    pub fn show_identities(&mut self) {
        self.menu("Identities", App::identity_rows);
    }

    fn identity_rows(&self) -> Vec<Row> {
        let Some(catalog) = &self.catalog else { return Vec::new() };
        let mut rows: Vec<Row> = catalog.identity_list().iter().map(own_row).collect();
        if rows.is_empty() {
            rows.push(Row::note("The vault has no identities.", ""));
        }
        let teams = catalog.team_identities();
        if !teams.is_empty() {
            rows.extend([Row::note("", ""), Row::note("Of the teams", "")]);
        }
        for (identity, mapped) in teams {
            let mut details = vec![match mapped {
                None => "to choose".to_string(),
                Some(Mapped::User(user)) => format!("the user {user}"),
                Some(Mapped::Identity(id)) => catalog.name(id),
            }];
            details.extend(catalog.shared_password(&identity.id).map(|shared| match shared.state {
                SharedState::New => "password shared, to approve".into(),
                SharedState::Approved => "password shared".into(),
                SharedState::NewSystems => "password shared, to approve for new systems".into(),
                SharedState::Other => "password shared, but this PC uses another one".into(),
            }));
            let users = catalog.team_identity_users(&identity.id);
            details.push(used_by(&users));
            rows.push(team_row(identity, details.join(" · "), users.is_empty()));
        }
        if catalog.takes_identities() || !catalog.teams().is_empty() {
            rows.push(Row::note("", ""));
            rows.push(Row::new("New identity…", "", App::new_identity).stays());
        }
        rows
    }

    fn new_identity(&mut self) {
        let Some(catalog) = &self.catalog else { return };
        let (teams, has_own) = (catalog.teams(), catalog.takes_identities());
        if teams.is_empty() {
            return self.identity_form(None);
        }
        self.menu("Where", move |_| {
            let own = has_own.then(|| Row::new("My vault", "", |app| app.identity_form(None)));
            let team = |team: &Named| {
                let chosen = team.clone();
                Row::new(format!("Team {}", team.name), "", move |app| app.new_team_identity(&chosen))
            };
            own.into_iter().chain(teams.iter().map(team)).collect()
        });
    }

    fn identity_form(&mut self, id: Option<String>) {
        let Some(catalog) = &self.catalog else { return };
        let draft = match &id {
            Some(id) => catalog.identity_draft(id),
            None => Some(IdentityDraft {
                name: String::new(),
                user: String::new(),
                password: PasswordDraft::None,
                key: KeyDraft::None,
            }),
        };
        let Some(draft) = draft else { return self.fail("this identity cannot be changed") };
        let files = with_present(catalog.key_files(id.as_deref()), &draft);
        let title = if id.is_some() { "Edit identity" } else { "New identity" };
        self.form(title, "Save", fields(&draft, &files), move |app, form| {
            let (id, draft) = (id.clone(), finished(&form.fields, &files));
            app.submit_change(form, move |c| c.save_identity(id.as_deref(), &draft));
        });
    }

    fn new_team_identity(&mut self, team: &Named) {
        let hint = "Everyone chooses on their own PC which user and key it is";
        let (team, fields) = (team.id.clone(), vec![Field::text("Name", "", hint), reference_field("")]);
        self.form("New identity of the team", "Save", fields, move |app, form| {
            let (team, name, reference) = (team.clone(), form.fields[0].value(), reference_in(form, 1));
            app.submit_change(form, move |c| c.add_team_identity(&team, name.trim(), reference.as_deref()));
        });
    }

    /// Only where its password is: with another name it would be another identity.
    fn edit_team_identity(&mut self, id: &str) {
        let Some((_, name, reference)) = self.catalog.as_ref().and_then(|c| c.team_identity(id)) else {
            return self.fail("this identity cannot be changed");
        };
        let (id, field) = (id.to_string(), reference_field(&reference.unwrap_or_default()));
        self.form(format!("Identity {name}"), "Save", vec![field], move |app, form| {
            let (id, reference) = (id.clone(), reference_in(form, 0));
            app.submit_change(form, move |c| c.set_team_reference(&id, reference.as_deref()));
        });
    }
}

fn reference_field(value: &str) -> Field {
    Field::text(
        "Password in 1Password (optional)",
        value,
        "op://vault/item/field, never the password: the team sees it",
    )
}

fn reference_in(form: &Form, index: usize) -> Option<String> {
    Some(form.fields[index].value().trim().to_string()).filter(|r| !r.is_empty())
}

fn own_row(identity: &IdentityInfo) -> Row {
    if !identity.editable {
        return Row::note(&identity.name, about(identity));
    }
    let named = Named { id: identity.id.clone(), name: identity.name.clone() };
    let (id, icon) = (named.id.clone(), named.clone());
    let mut row = Row::new(&identity.name, about(identity), move |app| app.identity_form(Some(id.clone()))).stays();
    row.more = vec![Command::new(&["i"], "Icon…", move |app| app.choose_other_icon(&icon))];
    if identity.users.is_empty() {
        row.more.push(Command::new(&["Del"], "Delete", move |app| {
            let id = named.id.clone();
            let about = "The identity disappears from every device that uses the vault.";
            app.confirm_removal(&named.name, about, move |c| c.delete_identity(&id));
        }));
    }
    row
}

fn team_row(identity: Named, detail: String, is_free: bool) -> Row {
    let [chosen, password, edited, icon] = std::array::from_fn(|_| identity.clone());
    let mut row = Row::new(&identity.name, detail, move |app| app.choose_identity(&chosen)).stays();
    row.more = vec![
        Command::new(&["p"], "Password…", move |app| app.choose_password(&password)),
        Command::new(&["e"], "Edit", move |app| app.edit_team_identity(&edited.id)),
        Command::new(&["i"], "Icon…", move |app| app.choose_other_icon(&icon)),
    ];
    if is_free {
        row.more.push(Command::new(&["Del"], "Delete", move |app| {
            let id = identity.id.clone();
            let about = "The identity disappears for the whole team. The one that you chose stays.";
            app.confirm_removal(&identity.name, about, move |c| c.delete_team_identity(&id));
        }));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_that_nobody_touches_changes_nothing() {
        let file = |name: &str| KeyDraft::File { file: name.into(), passphrase: String::new() };
        let passwords = [
            PasswordDraft::None,
            PasswordDraft::Prompt,
            PasswordDraft::Vault(String::new()),
            PasswordDraft::Manager("entry".into()),
            PasswordDraft::Other,
        ];
        let agent = KeyDraft::Agent("ssh-ed25519 AAA".into());
        let keys =
            [KeyDraft::None, agent, KeyDraft::Manager("k".into()), KeyDraft::External, file("a"), KeyDraft::Other];
        for known in [vec![], vec!["b".to_string()]] {
            for password in &passwords {
                for key in &keys {
                    let (password, key) = (password.clone(), key.clone());
                    let draft = IdentityDraft { name: "n".into(), user: "u".into(), password, key };
                    let files = with_present(known.clone(), &draft);
                    assert!(finished(&fields(&draft, &files), &files) == draft);
                }
            }
        }
    }
}
