//! Creates and changes the entries of a vault.

use gpui::{AnyElement, App, Context, ElementId, Entity, IntoElement, ParentElement, SharedString, Styled, div, px};
use gpui_winui::{Button, ComboBox, InfoBar, NumberBox, TextBox, TextWrapping};
use shellgate_core::{Catalog, Draft, LoginDraft, Named, SshDraft};

use crate::{
    category::CategoryForm, hub::Hub, icons::IconChoice, identities::IdentityForm, services::ServiceForm, text,
};

/// What the side pane is changing.
pub enum Form {
    Connection(Box<ConnectionForm>),
    Category(CategoryForm),
    Service(ServiceForm),
    Identity(Box<IdentityForm>),
}

/// One of the forms, for the controls that change it.
pub trait Part: Sized + 'static {
    fn of(form: &mut Form) -> Option<&mut Self>;
}

impl Part for ConnectionForm {
    fn of(form: &mut Form) -> Option<&mut Self> {
        if let Form::Connection(form) = form { Some(form) } else { None }
    }
}

pub fn change<F: Part>(hub: &Entity<Hub>, cx: &mut App, set: impl FnOnce(&mut F)) {
    hub.update(cx, |hub, cx| {
        if let Some(form) = hub.form.as_mut().and_then(F::of) {
            set(form);
        }
        cx.notify();
    })
}

pub fn text_box<F: Part>(
    id: ElementId,
    label: SharedString,
    value: &str,
    cx: &mut Context<Hub>,
    set: fn(&mut F, String),
) -> TextBox {
    let hub = cx.entity();
    TextBox::new(id).header(label).text(value.to_string()).on_text_changed(move |text, _, cx| {
        let text = text.to_string();
        change(&hub, cx, |form| set(form, text));
    })
}

pub fn number<F: Part>(
    id: ElementId,
    label: SharedString,
    port: u16,
    cx: &mut Context<Hub>,
    set: fn(&mut F, u16),
) -> NumberBox {
    let hub = cx.entity();
    NumberBox::new(id).header(label).value(f64::from(port)).minimum(1.0).maximum(f64::from(u16::MAX)).on_value_changed(
        move |value, _, cx| {
            // An empty box is not a number: the last valid port stays.
            if !value.is_nan() {
                change(&hub, cx, |form| set(form, value as u16));
            }
        },
    )
}

pub fn choice<F: Part>(
    id: ElementId,
    label: SharedString,
    options: Vec<String>,
    selected: Option<usize>,
    cx: &mut Context<Hub>,
    set: fn(&mut F, usize),
) -> ComboBox {
    let hub = cx.entity();
    ComboBox::new(id).header(label).stretch(true).items(options).selected_index(selected).on_selection_changed(
        move |index, _, cx| {
            if let Some(index) = index {
                change(&hub, cx, |form| set(form, index));
            }
        },
    )
}

pub fn pane(title: SharedString, error: Option<InfoBar>) -> gpui::Div {
    let title = div().text_size(px(20.0)).child(title);
    div().p(px(24.0)).flex().flex_col().gap(px(16.0)).child(title).children(error)
}

impl Form {
    /// A new connection, in `category` if it can have one.
    pub fn new(catalog: &Catalog, category: Option<&str>) -> Option<Self> {
        ConnectionForm::new(catalog, category).map(|form| Self::Connection(Box::new(form)))
    }

    pub fn edit(catalog: &Catalog, id: &str) -> Option<Self> {
        ConnectionForm::edit(catalog, id).map(|form| Self::Connection(Box::new(form)))
    }

    pub fn render(&self, error: Option<InfoBar>, cx: &mut Context<Hub>) -> AnyElement {
        match self {
            Self::Connection(form) => form.render(error, cx),
            Self::Category(form) => form.render(error, cx),
            Self::Service(form) => form.render(error, cx),
            Self::Identity(form) => form.render(error, cx),
        }
    }

    pub fn icon(&self) -> &IconChoice {
        match self {
            Self::Connection(form) => &form.icon,
            Self::Category(form) => &form.icon,
            Self::Service(form) => &form.icon,
            Self::Identity(form) => &form.icon,
        }
    }

    pub fn icon_mut(&mut self) -> &mut IconChoice {
        match self {
            Self::Connection(form) => &mut form.icon,
            Self::Category(form) => &mut form.icon,
            Self::Service(form) => &mut form.icon,
            Self::Identity(form) => &mut form.icon,
        }
    }

    pub fn buttons(&self, cx: &mut Context<Hub>) -> gpui::Div {
        let save =
            Button::new("save").accent().content(tr!("Save")).on_click(cx.listener(|hub, _, _, cx| match &hub.form {
                Some(Form::Connection(form)) => {
                    let (id, draft, icon) = (form.id.clone(), form.finished(), form.icon.chosen());
                    let work = move |c: &Catalog| {
                        let id = c.save(id.as_deref(), &draft)?;
                        icon.map_or(Ok(()), |icon| c.set_icon(&id, icon.as_ref())).map(|()| Some(id))
                    };
                    hub.change(work, text::edit_error, cx);
                }
                Some(Form::Category(form)) => {
                    let (id, draft, icon) = (form.id.clone(), form.finished(), form.icon.chosen());
                    let work = move |c: &Catalog| {
                        let id = c.save_category(id.as_deref(), &draft)?;
                        icon.map_or(Ok(()), |icon| c.set_icon(&id, icon.as_ref())).map(|()| None)
                    };
                    hub.change(work, text::edit_error, cx);
                }
                Some(Form::Service(form)) => {
                    let (host, id, draft) = (form.host.clone(), form.id.clone(), form.finished());
                    let icon = form.icon.chosen();
                    let work = move |c: &Catalog| {
                        let id = c.save_service(&host, id.as_deref(), &draft)?;
                        icon.map_or(Ok(()), |icon| c.set_icon(&id, icon.as_ref())).map(|()| Some(host))
                    };
                    hub.change(work, text::edit_error, cx);
                }
                Some(Form::Identity(form)) => hub.change(form.save(), text::edit_error, cx),
                None => {}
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
}

pub struct ConnectionForm {
    /// `None` for a new connection.
    id: Option<String>,
    draft: Draft,
    tags: String,
    /// Kept while an identity is selected, in case the user goes back.
    user: String,
    identities: Vec<Named>,
    gateways: Vec<Named>,
    /// Empty when the connection cannot change category.
    categories: Vec<Named>,
    icon: IconChoice,
}

impl ConnectionForm {
    fn new(catalog: &Catalog, category: Option<&str>) -> Option<Self> {
        let ssh =
            SshDraft { host: Some(String::new()), port: 22, gateway: None, login: LoginDraft::User(String::new()) };
        let draft = Draft { category: catalog.new_category()?, ssh: Some(ssh), ..Default::default() };
        let mut form = Self::with(catalog, None, draft);
        if let Some(category) = category.filter(|id| form.categories.iter().any(|c| c.id == *id)) {
            form.draft.category = category.into();
        }
        Some(form)
    }

    fn edit(catalog: &Catalog, id: &str) -> Option<Self> {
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
        let categories = catalog.categories_for(id.as_deref());
        let icon = IconChoice::of(id.as_deref());
        Self { tags: draft.tags.join(", "), identities, gateways, categories, icon, user, id, draft }
    }

    fn finished(&self) -> Draft {
        let tags = self.tags.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect();
        let mut draft = Draft { name: self.draft.name.trim().into(), tags, ..self.draft.clone() };
        if let Some(ssh) = &mut draft.ssh {
            ssh.host = ssh.host.as_ref().map(|h| h.trim().into());
        }
        draft
    }

    fn render(&self, error: Option<InfoBar>, cx: &mut Context<Hub>) -> AnyElement {
        let title = if self.id.is_some() { tr!("Edit") } else { tr!("New SSH connection") };
        let name = self.text_box(tr!("Name"), &self.draft.name, cx, |form, text| form.draft.name = text);
        let mut form = pane(title, error).child(name).children(self.category(cx));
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

    fn ssh(&mut self, change: impl FnOnce(&mut SshDraft)) {
        if let Some(ssh) = &mut self.draft.ssh {
            change(ssh);
        }
    }

    /// Controls keep their state by id, so each entry needs its own.
    fn control(&self, name: &str) -> ElementId {
        SharedString::from(format!("form/{}/{name}", self.id.as_deref().unwrap_or_default())).into()
    }

    fn text_box(
        &self,
        label: SharedString,
        value: &str,
        cx: &mut Context<Hub>,
        set: fn(&mut ConnectionForm, String),
    ) -> TextBox {
        text_box(self.control(&label), label, value, cx, set)
    }

    fn port(&self, port: u16, cx: &mut Context<Hub>) -> NumberBox {
        number(self.control("port"), tr!("Port"), port, cx, |form: &mut Self, port| form.ssh(|s| s.port = port))
    }

    fn category(&self, cx: &mut Context<Hub>) -> Option<ComboBox> {
        let names = self.categories.iter().map(|c| c.name.clone()).collect();
        let selected = self.categories.iter().position(|c| c.id == self.draft.category);
        let set = |form: &mut Self, index: usize| {
            if let Some(category) = form.categories.get(index) {
                form.draft.category.clone_from(&category.id);
            }
        };
        let is_open = !self.categories.is_empty();
        is_open.then(|| choice(self.control("category"), tr!("Category"), names, selected, cx, set))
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
        set: fn(&mut ConnectionForm, usize),
    ) -> ComboBox {
        let options = std::iter::once(none.to_string()).chain(options.iter().map(|o| o.name.clone())).collect();
        choice(self.control(&label), label, options, selected, cx, set)
    }
}
