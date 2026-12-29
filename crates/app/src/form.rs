//! Creates and changes the entries of a vault.

use gpui::{AnyElement, Context, ElementId, IntoElement, ParentElement, SharedString, Styled, div, px};
use gpui_winui::{Button, ComboBox, InfoBar, NumberBox, TextBox, TextWrapping};
use shellgate_core::{Catalog, Draft, LoginDraft, Named, SshDraft};

use crate::{hub::Hub, text};

pub struct Form {
    /// `None` for a new connection.
    id: Option<String>,
    draft: Draft,
    tags: String,
    /// Kept while an identity is selected, in case the user goes back.
    user: String,
    identities: Vec<Named>,
    gateways: Vec<Named>,
}

impl Form {
    pub fn new(catalog: &Catalog) -> Option<Self> {
        let ssh =
            SshDraft { host: Some(String::new()), port: 22, gateway: None, login: LoginDraft::User(String::new()) };
        let draft = Draft { category: catalog.new_category()?, ssh: Some(ssh), ..Default::default() };
        Some(Self::with(catalog, None, draft))
    }

    pub fn edit(catalog: &Catalog, id: &str) -> Option<Self> {
        Some(Self::with(catalog, Some(id.into()), catalog.draft(id)?))
    }

    fn with(catalog: &Catalog, id: Option<String>, draft: Draft) -> Self {
        let mut gateways = catalog.gateways_for(id.as_deref());
        gateways.retain(|g| Some(&g.id) != id.as_ref());
        let user = match draft.ssh.as_ref().map(|s| &s.login) {
            Some(LoginDraft::User(user)) => user.clone(),
            _ => String::new(),
        };
        let identities = catalog.identities_for(id.as_deref());
        Self { tags: draft.tags.join(", "), identities, gateways, user, id, draft }
    }

    fn finished(&self) -> Draft {
        let tags = self.tags.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect();
        let mut draft = Draft { name: self.draft.name.trim().into(), tags, ..self.draft.clone() };
        if let Some(ssh) = &mut draft.ssh {
            ssh.host = ssh.host.as_ref().map(|h| h.trim().into());
        }
        draft
    }

    pub fn render(&self, error: Option<InfoBar>, cx: &mut Context<Hub>) -> AnyElement {
        let title = if self.id.is_some() { tr!("Edit") } else { tr!("New SSH connection") };
        let mut form = div()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(div().text_size(px(20.0)).child(title))
            .children(error)
            .child(self.text_box(tr!("Name"), &self.draft.name, cx, |form, text| form.draft.name = text));
        if let Some(ssh) = &self.draft.ssh {
            let host = ssh.host.as_ref();
            form = form
                .children(
                    host.map(|h| self.text_box(tr!("Host"), h, cx, |form, text| form.ssh(|s| s.host = Some(text)))),
                )
                .child(self.port(ssh.port, cx))
                .child(self.login(ssh, cx))
                .children(matches!(ssh.login, LoginDraft::User(_)).then(|| {
                    self.text_box(tr!("User"), &self.user, cx, |form, text| {
                        form.user = text.trim().into();
                        let login = LoginDraft::User(form.user.clone());
                        form.ssh(|s| s.login = login);
                    })
                    .description(if ssh.host.is_none() {
                        tr!("Leave empty for the default user of the image.")
                    } else {
                        SharedString::default()
                    })
                }))
                .child(self.gateway(ssh, cx));
        }
        form.child(
            self.text_box(tr!("Tags"), &self.tags, cx, |form, text| form.tags = text)
                .description(tr!("Separated by commas. “prod” marks a production system.")),
        )
        .child(
            self.text_box(tr!("Notes"), &self.draft.notes, cx, |form, text| form.draft.notes = text)
                .accepts_return(true)
                .wrapping(TextWrapping::Wrap)
                .min_height(96.0),
        )
        .into_any_element()
    }

    pub fn buttons(&self, cx: &mut Context<Hub>) -> gpui::Div {
        let save = Button::new("save").accent().content(tr!("Save")).on_click(cx.listener(|hub, _, _, cx| {
            let Some(form) = &hub.form else { return };
            let (id, draft) = (form.id.clone(), form.finished());
            hub.change(move |c| c.save(id.as_deref(), &draft).map(Some), text::edit_error, cx);
        }));
        let cancel = Button::new("cancel").content(tr!("Cancel")).on_click(cx.listener(|hub, _, _, cx| {
            hub.error = None;
            match hub.selected {
                Some(_) => hub.form = None,
                None => hub.close_pane(cx),
            }
            cx.notify();
        }));
        div().flex().gap(px(8.0)).px(px(24.0)).py(px(16.0)).child(save).child(cancel)
    }

    fn ssh(&mut self, change: impl FnOnce(&mut SshDraft)) {
        if let Some(ssh) = &mut self.draft.ssh {
            change(ssh);
        }
    }

    /// Controls keep their state by id, so each entry needs its own.
    fn control(&self, name: &str) -> ElementId {
        SharedString::from(format!("form/{}/{name}", self.id.as_deref().unwrap_or_default())).into()
    }

    fn text_box(&self, label: SharedString, value: &str, cx: &mut Context<Hub>, set: fn(&mut Form, String)) -> TextBox {
        let hub = cx.entity();
        TextBox::new(self.control(&label)).header(label).text(value.to_string()).on_text_changed(move |text, _, cx| {
            let text = text.to_string();
            hub.update(cx, |hub, cx| {
                if let Some(form) = &mut hub.form {
                    set(form, text);
                }
                cx.notify();
            })
        })
    }

    fn port(&self, port: u16, cx: &mut Context<Hub>) -> NumberBox {
        let hub = cx.entity();
        NumberBox::new(self.control("port"))
            .header(tr!("Port"))
            .value(f64::from(port))
            .minimum(1.0)
            .maximum(f64::from(u16::MAX))
            .on_value_changed(move |value, _, cx| {
                // An empty box is not a number: the last valid port stays.
                if value.is_nan() {
                    return;
                }
                hub.update(cx, |hub, cx| {
                    if let Some(form) = &mut hub.form {
                        form.ssh(|s| s.port = value as u16);
                    }
                    cx.notify();
                })
            })
    }

    fn login(&self, ssh: &SshDraft, cx: &mut Context<Hub>) -> ComboBox {
        let selected = match &ssh.login {
            LoginDraft::User(_) => Some(0),
            LoginDraft::Identity(id) => self.identities.iter().position(|i| &i.id == id).map(|i| i + 1),
        };
        self.choice(
            tr!("Sign in with"),
            tr!("User of the connection"),
            &self.identities,
            selected,
            cx,
            |form, index| {
                let login = match index.checked_sub(1).and_then(|i| form.identities.get(i)) {
                    Some(identity) => LoginDraft::Identity(identity.id.clone()),
                    None => LoginDraft::User(form.user.clone()),
                };
                form.ssh(|s| s.login = login);
            },
        )
    }

    fn gateway(&self, ssh: &SshDraft, cx: &mut Context<Hub>) -> ComboBox {
        // XPipe also uses "this PC" as a gateway, which means none.
        let selected = ssh.gateway.as_ref().and_then(|id| self.gateways.iter().position(|g| &g.id == id));
        let selected = Some(selected.map_or(0, |i| i + 1));
        self.choice(tr!("Go through"), tr!("Nothing: connect directly"), &self.gateways, selected, cx, |form, index| {
            let gateway = index.checked_sub(1).and_then(|i| form.gateways.get(i)).map(|g| g.id.clone());
            form.ssh(|s| s.gateway = gateway);
        })
    }

    fn choice(
        &self,
        label: SharedString,
        none: SharedString,
        options: &[Named],
        selected: Option<usize>,
        cx: &mut Context<Hub>,
        set: fn(&mut Form, usize),
    ) -> ComboBox {
        let hub = cx.entity();
        ComboBox::new(self.control(&label))
            .header(label)
            .stretch(true)
            .items(std::iter::once(none.to_string()).chain(options.iter().map(|o| o.name.clone())))
            .selected_index(selected)
            .on_selection_changed(move |index, _, cx| {
                let Some(index) = index else { return };
                hub.update(cx, |hub, cx| {
                    if let Some(form) = &mut hub.form {
                        set(form, index);
                    }
                    cx.notify();
                })
            })
    }
}
