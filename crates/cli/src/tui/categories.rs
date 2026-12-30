//! The categories of the vault, and the identity that they give to the EC2 instances without one.

use ratatui::{layout::Rect, style::Stylize};
use shellgate_core::{Catalog, CategoryDraft, EditError, Named};

use super::{
    App,
    details::keep,
    dialog::{Field, NEVER, Row},
    ui::{Command, Flow, TEXT, Ui},
};

/// The options of a choice where the first is none of them, and the present one.
fn options(first: &str, named: &[Named], present: Option<&String>) -> (Vec<String>, usize) {
    let names = std::iter::once(first.to_string()).chain(named.iter().map(|n| n.name.clone())).collect();
    (names, named.iter().position(|n| Some(&n.id) == present).map_or(0, |i| i + 1))
}

fn chosen(named: &[Named], index: usize) -> Option<String> {
    index.checked_sub(1).map(|i| named[i].id.clone())
}

impl App {
    /// The category of a line of the list, if it can be changed.
    fn category_of(&self, line: &str) -> Option<(String, CategoryDraft)> {
        let id = line.strip_prefix("category/")?;
        Some((id.into(), self.catalog.as_ref()?.category_draft(id)?))
    }

    pub fn title_name(&self, line: &str) -> String {
        match (self.category_of(line), &self.catalog) {
            (Some((_, category)), _) => category.name,
            (None, Some(catalog)) => catalog.name(line),
            (None, None) => String::new(),
        }
    }

    /// What can be done with a line that is not a connection.
    pub fn title_commands(&self, line: &str) -> Vec<Command> {
        let Some((id, draft)) = self.category_of(line) else {
            let is_profile = self.catalog.as_ref().is_some_and(|c| !c.identities_for_group(line).is_empty());
            let id = line.to_string();
            let choose =
                Command::new(&["d"], "Identity of its instances…", move |app| app.choose_group_identity(&id));
            return is_profile.then_some(choose).into_iter().collect();
        };
        let named = Named { id: id.clone(), name: draft.name.clone() };
        let (edited, icon) = (id.clone(), named.clone());
        let mut commands = vec![
            Command::new(&["e"], "Edit category", move |app| app.category_form(Some(edited.clone()), draft.clone())),
            Command::new(&["i"], "Icon in the app…", move |app| app.choose_other_icon(&icon)),
        ];
        if !Catalog::is_default_category(&id) {
            commands.push(Command::new(&["Del"], "Delete category", move |app| {
                let id = named.id.clone();
                let about =
                    "Its connections and the categories in it are not deleted: they move to the category above.";
                app.confirm_removal(&named.name, about, move |c| c.delete_category(&id));
            }));
        }
        commands
    }

    pub fn draw_title(&self, line: &str, ui: &mut Ui, area: Rect) {
        let mut flow = Flow::new(area, &self.home.scroll);
        let commands = self.title_commands(line);
        if !commands.is_empty() {
            flow.line(ui, self.title_name(line).fg(TEXT).bold());
            flow.line(ui, "");
            flow.buttons(ui, &commands);
        }
        if let Some(catalog) = &self.catalog {
            let of_category = self.category_of(line).and_then(|(_, draft)| draft.identity);
            let identity = of_category.or_else(|| catalog.group_identity(line).map(Into::into));
            let name = identity.map(|i| catalog.name(&i)).unwrap_or_default();
            flow.field(ui, "Identity of the EC2 instances without one", &name);
        }
        flow.end(ui, &self.home.scroll);
    }

    /// In the category of `line`, if it can have others in it.
    pub fn new_category(&mut self, line: Option<String>) {
        let parent = line.and_then(|l| self.category_of(&l)).map(|(id, _)| id);
        self.category_form(None, CategoryDraft { parent, ..Default::default() });
    }

    fn category_form(&mut self, id: Option<String>, draft: CategoryDraft) {
        let Some(catalog) = &self.catalog else { return };
        let above = if id.is_none() { draft.parent.as_deref() } else { None };
        let mut parents = catalog.parents_for(id.as_deref(), above);
        let mut identities = catalog.identities_for_category(id.as_deref(), above);
        keep(&mut parents, draft.parent.as_ref(), "A category that is not readable");
        keep(&mut identities, draft.identity.as_ref(), "An identity that is not readable");
        let (names, at) = options("No category: at the top", &parents, draft.parent.as_ref());
        let mut inside = Field::choice("Inside", names, at);
        if id.as_deref().is_some_and(Catalog::is_default_category) {
            inside.only = Some(NEVER);
        }
        let (names, at) = options("That of the category above, if any", &identities, draft.identity.as_ref());
        let identity = Field::choice("Default identity, for the EC2 instances without one", names, at);
        let title = if id.is_some() { "Edit category" } else { "New category" };
        self.form(title, "Save", vec![Field::text("Name", &draft.name, ""), inside, identity], move |app, form| {
            let draft = CategoryDraft {
                name: form.fields[0].value().trim().into(),
                parent: chosen(&parents, form.fields[1].index()),
                identity: chosen(&identities, form.fields[2].index()),
            };
            let id = id.clone();
            app.submit_change(form, move |c| c.save_category(id.as_deref(), &draft));
        });
    }

    /// The default identity of the instances of an AWS profile.
    pub fn choose_group_identity(&mut self, profile: &str) {
        let Some(catalog) = &self.catalog else { return };
        let identities = catalog.identities_for_group(profile);
        let present = catalog.group_identity(profile).map(String::from);
        let title = format!("Identity of the instances of {}", catalog.name(profile));
        let profile = profile.to_string();
        self.menu(title, move |_| {
            let row = |identity: Option<&Named>| {
                let (profile, id) = (profile.clone(), identity.map(|i| i.id.clone()));
                let is_present = id == present;
                let name = identity.map_or("That of the category, if any", |i| &i.name);
                Row::new(name, "", move |app| {
                    let (profile, id) = (profile.clone(), id.clone());
                    app.change(
                        "Saving the identity",
                        move |c| c.set_group_identity(&profile, id.as_deref()),
                        |_, ()| {},
                    );
                })
                .chosen(is_present)
            };
            std::iter::once(None).chain(identities.iter().map(Some)).map(row).collect()
        });
    }

    pub fn confirm_removal(
        &mut self,
        name: &str,
        about: &str,
        remove: impl Fn(&Catalog) -> Result<(), EditError> + Clone + Send + 'static,
    ) {
        self.ask(format!("Delete “{name}”?"), about, "Delete", move |app| {
            app.change("Deleting", remove.clone(), |app, ()| app.say("Deleted"));
        });
    }
}
