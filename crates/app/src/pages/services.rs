//! Adds and changes the services of XPipe that a connection has.

use crate::ui::InfoBar;
use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString};
use shellgate_core::{PortService, Protocol, ServiceDraft};

use crate::{
    hub::Hub,
    icons::IconChoice,
    pages::form::{Form, Part, choice, number, pane, text_box},
};

const PROTOCOLS: [Protocol; 4] = [Protocol::None, Protocol::Http, Protocol::Https, Protocol::Custom];

pub struct ServiceForm {
    pub host: String,
    /// `None` for a new service.
    pub id: Option<String>,
    pub draft: ServiceDraft,
    /// Whether the service has a command of XPipe, which can only be kept.
    is_custom: bool,
    pub icon: IconChoice,
}

impl Part for ServiceForm {
    fn of(form: &mut Form) -> Option<&mut Self> {
        if let Form::Service(form) = form { Some(form) } else { None }
    }
}

impl ServiceForm {
    pub fn new(host: String) -> Self {
        let draft = ServiceDraft { name: String::new(), port: 80, protocol: Protocol::Http, path: String::new() };
        Self { host, id: None, draft, is_custom: false, icon: IconChoice::default() }
    }

    pub fn edit(host: String, PortService { id, draft, .. }: PortService) -> Self {
        let icon = IconChoice::of(Some(&id));
        Self { host, icon, id: Some(id), is_custom: draft.protocol == Protocol::Custom, draft }
    }

    pub fn finished(&self) -> ServiceDraft {
        let mut draft = self.draft.clone();
        draft.name = draft.name.trim().into();
        draft.path = match draft.protocol {
            Protocol::Http | Protocol::Https => draft.path.trim().into(),
            Protocol::None | Protocol::Custom => String::new(),
        };
        draft
    }

    pub fn render(&self, error: Option<InfoBar>, cx: &mut Context<Hub>) -> AnyElement {
        let title = if self.id.is_some() { tr!("Edit service") } else { tr!("New service") };
        let control = |name| {
            let id = self.id.as_deref().unwrap_or_default();
            SharedString::from(format!("service/{}/{id}/{name}", self.host)).into()
        };
        let protocols = PROTOCOLS.into_iter().filter(|p| self.is_custom || *p != Protocol::Custom);
        let names = protocols.map(|p| match p {
            Protocol::None => tr!("Not specified").to_string(),
            Protocol::Http => "HTTP".into(),
            Protocol::Https => "HTTPS".into(),
            Protocol::Custom => tr!("Command of XPipe").to_string(),
        });
        let selected = PROTOCOLS.iter().position(|p| *p == self.draft.protocol);
        let form = pane(title, error)
            .child(text_box(control("name"), tr!("Name"), &self.draft.name, cx, |form: &mut Self, text| {
                form.draft.name = text;
            }))
            .child(choice(
                control("protocol"),
                tr!("Protocol"),
                names.collect(),
                selected,
                cx,
                |form: &mut Self, index| {
                    let Some(protocol) = PROTOCOLS.get(index) else { return };
                    // The usual port follows, one chosen by the user stays.
                    form.draft.port = match (protocol, form.draft.port) {
                        (Protocol::Https, 80) => 443,
                        (Protocol::Http, 443) => 80,
                        (_, port) => port,
                    };
                    form.draft.protocol = *protocol;
                },
            ))
            .child(number(control("port"), tr!("Port"), self.draft.port, cx, |form: &mut Self, port| {
                form.draft.port = port;
            }));
        let has_path = matches!(self.draft.protocol, Protocol::Http | Protocol::Https);
        let path = has_path.then(|| {
            text_box(control("path"), tr!("Path"), &self.draft.path, cx, |form: &mut Self, text| form.draft.path = text)
                .description(tr!("The page to open, such as /login. It may be empty."))
        });
        form.children(path).into_any_element()
    }
}
