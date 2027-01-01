//! Creates, changes and deletes the categories of a vault.

use crate::ui::{ContentDialog, ContentDialogButton, ContentDialogResult, InfoBar, icons::glyphs};
use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString};
use shellgate_core::{Catalog, CategoryDraft, Named};

use crate::{
    hub::Hub,
    icons::IconChoice,
    pages::form::{Form, Part, choice, pane, text_box},
    text,
    widgets::{IconButton, icon_button},
};

pub struct CategoryForm {
    /// `None` for a new category.
    pub id: Option<String>,
    pub draft: CategoryDraft,
    parents: Vec<Named>,
    identities: Vec<Named>,
    pub icon: IconChoice,
}

/// What the user is asked to confirm before it is deleted, besides the connections.
pub enum Removal {
    Category(Named),
    /// With the connection that has it.
    Service {
        host: String,
        service: Named,
    },
    Identity(Named),
    /// The name that the connections of a team ask for.
    TeamIdentity(Named),
}

impl Part for CategoryForm {
    fn of(form: &mut Form) -> Option<&mut Self> {
        if let Form::Category(form) = form { Some(form) } else { None }
    }
}

impl CategoryForm {
    fn new(catalog: &Catalog, parent: Option<&str>) -> Self {
        // One that cannot be changed, such as that of a team, cannot have others in it.
        let parent = parent.filter(|p| catalog.category_draft(p).is_some());
        let draft = CategoryDraft { name: String::new(), parent: parent.map(Into::into), identity: None };
        Self {
            id: None,
            parents: catalog.parents_for(None, parent),
            identities: catalog.identities_for_category(None, parent),
            draft,
            icon: IconChoice::default(),
        }
    }

    fn edit(catalog: &Catalog, id: &str) -> Option<Self> {
        let draft = catalog.category_draft(id)?;
        let parents = catalog.parents_for(Some(id), None);
        let identities = catalog.identities_for_category(Some(id), None);
        Some(Self { id: Some(id.into()), parents, identities, draft, icon: IconChoice::of(Some(id)) })
    }

    pub fn finished(&self) -> CategoryDraft {
        CategoryDraft { name: self.draft.name.trim().into(), ..self.draft.clone() }
    }

    pub fn render(&self, error: Option<InfoBar>, cx: &mut Context<Hub>) -> AnyElement {
        let title = if self.id.is_some() { tr!("Edit category") } else { tr!("New category") };
        let control = |name| SharedString::from(format!("category/{}/{name}", self.id.as_deref().unwrap_or_default()));
        let selected = self.identities.iter().position(|i| Some(&i.id) == self.draft.identity.as_ref());
        let names = self.identities.iter().map(|i| i.name.clone());
        let names = std::iter::once(tr!("That of the category above, if any").to_string()).chain(names).collect();
        let selected = Some(selected.map_or(0, |i| i + 1));
        let label = tr!("Default identity, for the EC2 instances without one");
        let identity = choice(control("identity").into(), label, names, selected, cx, |form: &mut Self, index| {
            form.draft.identity = index.checked_sub(1).and_then(|i| form.identities.get(i)).map(|i| i.id.clone());
        });
        let form = pane(title, error).child(text_box(
            control("name").into(),
            tr!("Name"),
            &self.draft.name,
            cx,
            |form: &mut Self, text| form.draft.name = text,
        ));
        if self.id.as_deref().is_some_and(Catalog::is_default_category) {
            return form.child(identity).into_any_element();
        }
        let selected = self.parents.iter().position(|p| Some(&p.id) == self.draft.parent.as_ref());
        let names = self.parents.iter().map(|p| p.name.clone());
        let names = std::iter::once(tr!("No category: at the top").to_string()).chain(names).collect();
        let selected = Some(selected.map_or(0, |i| i + 1));
        form.child(choice(control("parent").into(), tr!("Inside"), names, selected, cx, |form: &mut Self, index| {
            form.draft.parent = index.checked_sub(1).and_then(|i| form.parents.get(i)).map(|p| p.id.clone());
        }))
        .child(identity)
        .into_any_element()
    }
}

impl Hub {
    /// The category that is shown, as the vault calls it.
    pub fn shown_category(&self) -> Option<&str> {
        self.category.as_deref()?.strip_prefix("category/")
    }

    pub fn edit_category(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select(None, cx);
        self.form = self.catalog.as_ref().and_then(|c| CategoryForm::edit(c, id)).map(Form::Category);
        cx.notify();
    }

    pub fn remove_category(&mut self, category: Named, cx: &mut Context<Self>) {
        self.removing = Some(Removal::Category(category));
        cx.notify();
    }

    /// The category of a line of the list, if it can be changed.
    pub fn editable_category(&self, line: &str) -> Option<Named> {
        let id = line.strip_prefix("category/")?;
        Some(Named { id: id.into(), name: self.catalog.as_ref()?.category_draft(id)?.name })
    }

    /// What can be done with the categories, and with the one that is shown.
    pub fn category_buttons(&self, cx: &mut Context<Self>) -> Vec<IconButton> {
        let new = cx.listener(|hub, _, _, cx| {
            hub.select(None, cx);
            let parent = hub.shown_category();
            hub.form = hub.catalog.as_ref().map(|c| Form::Category(CategoryForm::new(c, parent)));
            cx.notify();
        });
        let mut out = vec![icon_button("new-category", glyphs::NEW_FOLDER, tr!("New category")).on_click(new)];
        let shown = self.shown_category().and_then(|id| Some((id, self.catalog.as_ref()?.category_draft(id)?)));
        let Some((id, draft)) = shown else { return out };
        let edited = id.to_string();
        let edit = cx.listener(move |hub, _, _, cx| hub.edit_category(&edited, cx));
        out.push(icon_button("edit-category", glyphs::EDIT, tr!("Edit category")).on_click(edit));
        if !Catalog::is_default_category(id) {
            let category = Named { id: id.into(), name: draft.name };
            let delete = cx.listener(move |hub, _, _, cx| hub.remove_category(category.clone(), cx));
            out.push(icon_button("delete-category", glyphs::DELETE, tr!("Delete category")).on_click(delete));
        }
        out
    }

    pub fn removal_dialog(&self, cx: &mut Context<Self>) -> ContentDialog {
        let (name, warning) = match &self.removing {
            Some(Removal::Category(category)) => (
                category.name.clone(),
                tr!("Its connections and the categories in it are not deleted: they move to the category above."),
            ),
            Some(Removal::Service { service, .. }) => (
                service.name.clone(),
                tr!("The service disappears from every device that uses the vault. The remote system does not change."),
            ),
            Some(Removal::Identity(identity)) => {
                (identity.name.clone(), tr!("The identity disappears from every device that uses the vault."))
            }
            Some(Removal::TeamIdentity(identity)) => (
                identity.name.clone(),
                tr!("The identity disappears for the whole team. The one that you chose stays."),
            ),
            None => Default::default(),
        };
        let hub = cx.entity();
        ContentDialog::new("confirm-removal")
            .open(self.removing.is_some())
            .title(tr!("Delete “%{name}”?", name = name))
            .content(warning)
            .primary_button_text(tr!("Delete"))
            .close_button_text(tr!("Cancel"))
            .default_button(ContentDialogButton::Close)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    match hub.removing.take().filter(|_| result == ContentDialogResult::Primary) {
                        Some(Removal::Category(category)) => {
                            hub.category = None;
                            hub.change(move |c| c.delete_category(&category.id).map(|()| None), text::edit_error, cx);
                        }
                        Some(Removal::Service { host, service }) => {
                            hub.change(move |c| c.delete(&service.id).map(|()| Some(host)), text::edit_error, cx);
                        }
                        Some(Removal::Identity(identity)) => {
                            hub.change(move |c| c.delete_identity(&identity.id).map(|()| None), text::edit_error, cx);
                        }
                        Some(Removal::TeamIdentity(identity)) => {
                            let work = move |c: &Catalog| c.delete_team_identity(&identity.id).map(|()| None);
                            hub.change(work, text::edit_error, cx);
                        }
                        None => {}
                    }
                    cx.notify();
                })
            })
    }
}
