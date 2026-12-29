//! The repository of the chosen connection: its link, its clone and the IDEs that open it.

use std::path::PathBuf;

use ratatui::style::Stylize;
use shellgate_core::{
    Difference, Ide, Item, Location, Project, ProjectOrigin, RepoError, Repository, compare, has_origins, ides,
    link_folder, origins,
};

use super::{
    App,
    dialog::{Field, Row},
    ui::{DIM, FAINT, Flow, TEXT, Ui},
};

const LOOKING: &str = "Looking for the clone";

pub struct ProjectView {
    item: Item,
    repository: Option<Repository>,
    /// The Compose project or the service that has the link.
    owner: Option<String>,
    linkable: bool,
    /// What this PC knows, after a search.
    project: Option<Project>,
    clone: Option<Location>,
    folder: Option<PathBuf>,
    /// The repositories that the container names. `None` before asking.
    origins: Option<Vec<ProjectOrigin>>,
    difference: Option<Difference>,
}

impl App {
    /// Shows the project of the chosen connection, unless it is already there.
    pub fn load_project(&mut self) {
        let (Some(item), Some(catalog)) = (self.chosen_item().cloned(), self.catalog.clone()) else {
            self.project = None;
            return;
        };
        let (repository, owner) = catalog.repository(&item.id).map(|(r, o)| (r.clone(), o)).unzip();
        if self.project.as_ref().is_some_and(|p| p.item.id == item.id && p.repository == repository) {
            return;
        }
        let linkable = catalog.is_linkable(&item.id);
        let is_linked = repository.is_some();
        self.project = (linkable || is_linked).then(|| ProjectView {
            item,
            repository,
            owner: owner.flatten(),
            linkable,
            project: None,
            clone: None,
            folder: None,
            origins: None,
            difference: None,
        });
        if is_linked {
            self.find_clone();
        }
    }

    fn find_clone(&mut self) {
        let distribution = self.settings.distribution.clone();
        self.project_work(
            LOOKING,
            move |catalog, id| {
                let project = Project::of(catalog, id, distribution.as_deref())?;
                let clone = project.find()?;
                let folder = if clone.is_none() { Some(project.default_folder()?.folder()) } else { None };
                Ok((project, clone, folder))
            },
            |app, (project, clone, folder)| {
                if let Some(view) = &mut app.project {
                    (view.project, view.clone, view.folder) = (Some(project), clone, folder);
                }
            },
        );
    }

    /// Runs something slow for the present project. What it gives is lost if the user goes to another one.
    fn project_work<T: Send + 'static>(
        &mut self,
        label: &str,
        work: impl FnOnce(&shellgate_core::Catalog, &str) -> Result<T, RepoError> + Send + 'static,
        done: impl FnOnce(&mut App, T) + 'static,
    ) {
        let (Some(catalog), Some(view)) = (self.catalog.clone(), &self.project) else { return };
        let (id, asked) = (view.item.id.clone(), view.item.id.clone());
        let work = move || work(&catalog, &asked).map_err(|e| e.to_string());
        self.work(label, work, move |app, result| {
            if app.project.as_ref().is_none_or(|p| p.item.id != id) {
                return;
            }
            match result {
                Ok(value) => done(app, value),
                Err(error) => app.fail(error),
            }
        });
    }

    /// Changes the link in the vault, then looks for the clone again.
    fn link_project(
        &mut self,
        work: impl FnOnce(&shellgate_core::Catalog, &str) -> Result<(), RepoError> + Send + 'static,
    ) {
        self.project_work("Linking", work, |app, ()| {
            app.project = None;
            app.changed();
        });
    }

    pub fn has_clone(&self, id: &str) -> bool {
        self.project.as_ref().is_some_and(|p| p.item.id == id && p.clone.is_some())
    }

    fn last_ide(&self) -> Option<Ide> {
        let wanted = self.project.as_ref()?.project.as_ref()?.ide.clone();
        let mut known = ides();
        let at = known.iter().position(|i| Some(i.name) == wanted.as_deref()).unwrap_or(0);
        (at < known.len()).then(|| known.swap_remove(at))
    }

    pub fn open_in_last_ide(&mut self) {
        if let Some(ide) = self.last_ide() {
            self.open_in_ide(ide);
        }
    }

    fn open_in_ide(&mut self, ide: Ide) {
        let Some(view) = &mut self.project else { return };
        let (Some(clone), Some(project)) = (view.clone.clone(), &mut view.project) else { return };
        project.ide = Some(ide.name.into());
        let project = project.clone();
        self.project_work(
            &format!("Opening {}", ide.name),
            move |_, _| {
                ide.open(&clone)?;
                project.remember_ide(ide.name)
            },
            |_, ()| {},
        );
    }

    fn ask_origins(&mut self) {
        let Some(view) = &self.project else { return };
        let (clone, linked) = (view.clone.clone(), view.repository.clone());
        self.project_work(
            "Asking the container",
            move |catalog, id| {
                let origins = origins(catalog, id)?;
                let running = origins.iter().find(|o| linked.as_ref().is_some_and(|l| l.is_same(&o.repository)));
                let difference = match (&clone, running.and_then(|o| o.revision.as_ref())) {
                    (Some(clone), Some(revision)) => Some(compare(clone, revision)?),
                    _ => None,
                };
                Ok((origins, difference))
            },
            |app, (origins, difference)| {
                if let Some(view) = &mut app.project {
                    (view.origins, view.difference) = (Some(origins), difference);
                }
            },
        );
    }

    fn clone_project(&mut self, folder: Option<String>) {
        let Some(view) = &self.project else { return };
        let mut arguments = vec!["clone".to_string(), view.item.id.clone()];
        arguments.extend(folder.into_iter().flat_map(|f| ["--into".into(), f]));
        self.run_outside(arguments);
        // Looks for the clone again.
        self.project = None;
    }

    fn ask_folder(&mut self, title: &str, yes: &str, hint: &str, then: impl Fn(&mut App, String) + 'static) {
        self.form(title, yes, vec![Field::text("Folder", "", hint)], move |app, form| {
            let folder = form.fields[0].value().trim().trim_matches('"').to_string();
            if !PathBuf::from(&folder).is_absolute() {
                return app.end_form(form.id, Err(r"Write the whole path, such as C:\projects.".into()));
            }
            app.end_form(form.id, Ok(()));
            then(app, folder);
        });
    }

    pub fn show_project(&mut self) {
        let Some(view) = &self.project else { return };
        self.menu(format!("Project of {}", view.item.name), App::project_rows);
    }

    fn project_rows(&self) -> Vec<Row> {
        let Some(view) = &self.project else { return Vec::new() };
        let mut rows = Vec::new();
        let use_folder = |app: &mut App| {
            let hint = r"Also \\wsl.localhost\distribution\folder";
            app.ask_folder("Use an existing clone", "Use", hint, |app, folder| {
                app.link_project(move |catalog, id| link_folder(catalog, id, &PathBuf::from(folder)).map(drop));
            });
        };
        let Some(repository) = &view.repository else {
            rows.push(Row::new("Link a repository…", "GitHub, GitLab or another server", |app| {
                let field = Field::text("Address", "", "Such as https://github.com/owner/name");
                app.form("Link a repository", "Link", vec![field], |app, form| {
                    match Repository::parse(form.fields[0].value().trim()) {
                        Some(repository) => {
                            app.end_form(form.id, Ok(()));
                            app.link_project(move |c, id| Ok(c.link(id, Some(&repository))?));
                        }
                        None => app.end_form(form.id, Err(super::sentence(&RepoError::Address.to_string()))),
                    }
                });
            }));
            rows.push(Row::new("Use an existing clone…", "", use_folder));
            for origin in view.origins.iter().flatten() {
                let (title, origin) = (format!("Link {}", origin.repository.title()), origin.clone());
                rows.push(Row::new(title, "found in the container", move |app| {
                    let origin = origin.clone();
                    app.link_project(move |catalog, id| match &origin.folder {
                        Some(folder) => link_folder(catalog, id, folder).map(drop),
                        None => Ok(catalog.link(id, Some(&origin.repository))?),
                    });
                }));
            }
            if view.origins.as_ref().is_some_and(Vec::is_empty) {
                rows.push(Row::note("The container does not tell where it comes from.", ""));
            }
            if has_origins(&view.item) && view.origins.is_none() {
                rows.push(Row::new("Find the repository", "asks the container", App::ask_origins).stays());
            }
            return rows;
        };
        let owner = view.owner.as_ref().map(|o| format!("linked to {o}")).unwrap_or_default();
        rows.push(Row::note(repository.title(), owner));
        if let Some(clone) = &view.clone {
            rows.push(Row::note(clone.folder().display().to_string(), ""));
            if let Some(difference) = view.difference {
                rows.push(Row::note(difference_text(difference), ""));
            } else if view.origins.is_some() {
                rows.push(Row::note("The container does not tell the commit it runs.", ""));
            }
            rows.push(Row::note("", ""));
            let last = self.last_ide().map(|i| i.name);
            let mut known = ides();
            known.sort_by_key(|i| Some(i.name) != last);
            for ide in known {
                let name = ide.name;
                rows.push(Row::new(format!("Open in {name}"), "", move |app| {
                    if let Some(ide) = ides().into_iter().find(|i| i.name == name) {
                        app.open_in_ide(ide);
                    }
                }));
            }
            if has_origins(&view.item) {
                rows.push(Row::new("Compare with what is running", "", App::ask_origins).stays());
            }
        } else if let Some(folder) = &view.folder {
            rows.push(Row::note("Not on this PC yet", ""));
            rows.push(Row::note("", ""));
            rows.push(Row::new("Clone", format!("in {}", folder.display()), |app| app.clone_project(None)));
            rows.push(Row::new("Clone in another folder…", "", |app| {
                let hint = "The folder that receives the clone";
                app.ask_folder("Clone in another folder", "Clone", hint, |app, f| app.clone_project(Some(f)));
            }));
        } else {
            rows.push(Row::note(if self.is_working(LOOKING) { "Looking for a clone…" } else { "" }, ""));
        }
        rows.push(Row::new("Use an existing clone…", "", use_folder));
        let page = repository.page();
        rows.push(Row::new("Open the page", page.clone(), move |app| app.browse(&page)));
        if view.linkable && view.owner.is_none() {
            rows.push(Row::new("Remove the link", "the clone stays", |app| {
                app.link_project(|catalog, id| Ok(catalog.link(id, None)?));
            }));
        }
        rows
    }

    pub fn draw_project(&self, item: &Item, ui: &mut Ui, flow: &mut Flow) {
        let Some(view) = self.project.as_ref().filter(|p| p.item.id == item.id) else { return };
        let Some(repository) = &view.repository else { return };
        flow.line(ui, "");
        flow.line(ui, "Project".fg(FAINT));
        flow.line(ui, repository.title().fg(TEXT));
        let place = match (&view.clone, &view.folder) {
            (Some(clone), _) => clone.folder().display().to_string(),
            (None, Some(_)) => "Not on this PC yet".into(),
            (None, None) => String::new(),
        };
        flow.text(ui, &place, DIM);
    }
}

fn difference_text(difference: Difference) -> String {
    match difference {
        Difference::Unknown => "It runs a commit that the clone does not have: fetch first.".into(),
        Difference::Commits { only_running: 0, only_local: 0 } => "It runs the same commit as the clone.".into(),
        Difference::Commits { only_running, only_local } => {
            format!("Commits only in what is running: {only_running}. Only in the clone: {only_local}.")
        }
    }
}
