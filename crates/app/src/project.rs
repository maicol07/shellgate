//! The repository of the selected connection: its link, its clone and the IDEs that open it.

use std::{path::PathBuf, time::Duration};

use gpui::{
    AsyncApp, Context, IntoElement, ParentElement, PathPromptOptions, SharedString, Styled, WeakEntity, div,
    prelude::*, px,
};
use gpui_winui::{
    Button, DropDownButton, HyperlinkButton, MenuFlyout, MenuFlyoutItem, MenuFlyoutItemBase, ProgressRing, SplitButton,
    TextBox, paint::hsla, theme::Thickness,
};
use shellgate_core::{
    Catalog, Difference, Ide, Item, Location, Project, ProjectOrigin, RepoError, Repository, clone_in_terminal,
    compare, has_origins, link_folder, origins,
};

use crate::{
    hub::{Colors, Hub},
    text,
};

/// How often to look for the end of a clone.
const POLL: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct ProjectView {
    id: String,
    repository: Option<Repository>,
    /// The Compose project or the service that has the link.
    owner: Option<String>,
    linkable: bool,
    /// What this PC knows, once `busy` ends.
    project: Option<Project>,
    clone: Option<Location>,
    folder: Option<PathBuf>,
    /// The repositories that the container names. `None` before asking.
    origins: Option<Vec<ProjectOrigin>>,
    difference: Option<Difference>,
    busy: bool,
    cloning: bool,
    address: String,
    error: Option<SharedString>,
}

impl Hub {
    /// Shows the project of the selected connection, unless it is already there.
    pub fn load_project(&mut self, cx: &mut Context<Self>) {
        let (Some(catalog), Some(id)) = (&self.catalog, &self.selected) else {
            self.project = None;
            return;
        };
        let (repository, owner) = catalog.repository(id).map(|(r, o)| (r.clone(), o)).unzip();
        if self.project.as_ref().is_some_and(|p| p.id == *id && p.repository == repository) {
            return;
        }
        let (id, distribution) = (id.clone(), self.settings.distribution.clone());
        let linked = repository.is_some();
        let linkable = catalog.is_linkable(&id);
        let owner = owner.flatten();
        self.project = Some(ProjectView { id: id.clone(), repository, owner, linkable, ..Default::default() });
        if linked {
            self.project_work(
                cx,
                move |catalog| {
                    let project = Project::of(catalog, &id, distribution.as_deref())?;
                    let clone = project.find()?;
                    let folder = if clone.is_none() { Some(project.default_folder()?.folder()) } else { None };
                    Ok((project, clone, folder))
                },
                |view, (project, clone, folder)| {
                    (view.project, view.clone, view.folder) = (Some(project), clone, folder);
                },
            );
        }
    }

    /// Runs something slow for the selected project, and shows what it gives.
    fn project_work<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Catalog) -> Result<T, RepoError> + Send + 'static,
        show: impl FnOnce(&mut ProjectView, T) + 'static,
    ) {
        let (Some(catalog), Some(view)) = (self.catalog.clone(), &mut self.project) else { return };
        (view.busy, view.error) = (true, None);
        let id = view.id.clone();
        let work = cx.background_spawn(async move { work(&catalog) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                let Some(view) = hub.project.as_mut().filter(|p| p.id == id) else { return };
                view.busy = false;
                match result {
                    Ok(value) => show(view, value),
                    Err(error) => view.error = Some(text::repo_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Changes the link in the vault, then loads and sends it.
    fn link_project(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Catalog, &str) -> Result<(), RepoError> + Send + 'static,
    ) {
        let Some(id) = self.project.as_ref().map(|p| p.id.clone()) else { return };
        let hub = cx.entity().downgrade();
        let app = cx.to_async();
        self.project_work(
            cx,
            move |catalog| work(catalog, &id),
            move |view, ()| {
                // Forces to look for the clone again.
                view.id.clear();
                app.spawn(async move |cx| {
                    let _ = hub.update(cx, |hub, cx| {
                        hub.reload(cx);
                        hub.sync(cx);
                    });
                })
                .detach();
            },
        );
    }

    fn link_address(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &mut self.project else { return };
        match Repository::parse(&view.address) {
            Some(repository) => self.link_project(cx, move |c, id| Ok(c.link(id, Some(&repository))?)),
            None => view.error = Some(text::repo_error(&RepoError::Address)),
        }
        cx.notify();
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>, then: fn(&mut Self, PathBuf, &mut Context<Self>)) {
        let Some(id) = self.project.as_ref().map(|p| p.id.clone()) else { return };
        let options = PathPromptOptions { files: false, directories: true, multiple: false, prompt: None };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let Ok(Ok(Some(mut folders))) = chosen.await else { return };
            let _ = hub.update(cx, |hub, cx| {
                // The user may have moved to another connection in the meantime.
                if let Some(folder) = folders.pop().filter(|_| hub.project.as_ref().is_some_and(|p| p.id == id)) {
                    then(hub, folder, cx);
                }
            });
        })
        .detach();
    }

    fn use_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.link_project(cx, move |catalog, id| link_folder(catalog, id, &folder).map(drop));
    }

    /// Clones in a terminal, where `git` can ask for what it needs.
    fn clone_project(&mut self, into: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(view) = &self.project else { return };
        let Some(item) = self.items.iter().find(|i| i.id == view.id).cloned() else { return };
        let Some(project) = view.project.clone() else { return };
        let error = self.in_terminal(|w, workspace| clone_in_terminal(w, workspace, &item, into.as_deref()), cx);
        let Some(view) = &mut self.project else { return };
        view.error = error;
        cx.notify();
        if view.error.is_some() || std::mem::replace(&mut view.cloning, true) {
            return;
        }
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(POLL).await;
                let known = project.clone();
                let clone = cx.background_spawn(async move { known.known().ok().flatten() }).await;
                let is_over = hub.update(cx, |hub, cx| {
                    let view = hub.project.as_mut().filter(|p| p.id == project.id && p.cloning);
                    let Some(view) = view else { return true };
                    if clone.is_some() {
                        (view.clone, view.cloning) = (clone, false);
                        cx.notify();
                    }
                    !view.cloning
                });
                if is_over.unwrap_or(true) {
                    return;
                }
            }
        })
        .detach();
    }

    fn open_project(&mut self, ide: Ide, cx: &mut Context<Self>) {
        let Some(view) = &mut self.project else { return };
        let (Some(clone), Some(project)) = (view.clone.clone(), &mut view.project) else { return };
        project.ide = Some(ide.name.into());
        let project = project.clone();
        self.project_work(
            cx,
            move |_| {
                ide.open(&clone)?;
                project.remember_ide(ide.name)
            },
            |_, ()| {},
        );
    }

    fn ask_origins(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &self.project else { return };
        let (id, clone, linked) = (view.id.clone(), view.clone.clone(), view.repository.clone());
        self.project_work(
            cx,
            move |catalog| {
                let origins = origins(catalog, &id)?;
                let running = origins.iter().find(|o| linked.as_ref().is_some_and(|l| l.is_same(&o.repository)));
                let difference = match (&clone, running.and_then(|o| o.revision.as_ref())) {
                    (Some(clone), Some(revision)) => Some(compare(clone, revision)?),
                    _ => None,
                };
                Ok((origins, difference))
            },
            |view, (origins, difference)| (view.origins, view.difference) = (Some(origins), difference),
        );
    }

    pub fn project_section(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let view = self.project.as_ref().filter(|p| p.id == item.id && (p.linkable || p.repository.is_some()))?;
        let small = |text: SharedString| div().text_size(px(12.0)).text_color(colors.secondary).child(text);
        let button =
            |id: &'static str, label: SharedString| Button::new(id).stretch(true).disabled(view.busy).content(label);
        let row = |button: Button| div().flex_none().child(button);
        let mut section = div().flex().flex_col().gap(px(8.0));
        // Only these can say where they come from.
        let is_container = has_origins(item);
        if let Some(repository) = &view.repository {
            section = section
                .child(
                    div().flex().child(
                        HyperlinkButton::new("project-page")
                            .padding(Thickness::uniform(0.0))
                            .content(SharedString::from(repository.title()))
                            .navigate_uri(repository.page()),
                    ),
                )
                .children(view.owner.as_ref().map(|o| small(tr!("Linked to %{name}", name = o))));
            let mut more = Vec::new();
            let mut row = div().flex().gap(px(8.0));
            if let Some(clone) = &view.clone {
                section = section.child(small(clone.folder().to_string_lossy().into_owned().into()));
                row = row.children(self.ide_button(view, cx));
                if is_container {
                    more.push(command(tr!("Compare with what is running"), cx, Self::ask_origins));
                    section = section.children(view.difference.map(|d| small(text::difference(d))));
                    let is_silent = view.origins.is_some() && view.difference.is_none();
                    let silent = is_silent.then(|| small(tr!("The container does not tell the commit it runs.")));
                    section = section.children(silent);
                }
            } else if let Some(folder) = &view.folder {
                section = section.child(small(match view.cloning {
                    true => tr!("The clone goes on in the terminal."),
                    false => tr!("Not on this PC yet. New clones go in %{folder}", folder = folder.display()),
                }));
                let clone = cx.listener(|hub, _, _, cx| hub.clone_project(None, cx));
                row = row.child(
                    Button::new("project-clone").accent().disabled(view.busy).content(tr!("Clone")).on_click(clone),
                );
                more.push(command(tr!("Clone in another folder…"), cx, |hub, cx| {
                    hub.choose_folder(cx, |hub, folder, cx| hub.clone_project(Some(folder), cx));
                }));
            }
            more.push(command(tr!("Use an existing clone…"), cx, |hub, cx| hub.choose_folder(cx, Self::use_folder)));
            if view.linkable && view.owner.is_none() {
                more.push(command(tr!("Remove the link"), cx, |hub, cx| {
                    hub.link_project(cx, |catalog, id| Ok(catalog.link(id, None)?));
                }));
            }
            section = section.child(
                row.child(
                    DropDownButton::new("project-more")
                        .content(tr!("More"))
                        .disabled(view.busy)
                        .flyout(MenuFlyout::new("project-menu").items(more)),
                ),
            );
        } else {
            let hub = cx.entity();
            let address = TextBox::new("project-address")
                .text(view.address.clone())
                .header(tr!("Repository on GitHub, GitLab or another server"))
                .on_text_changed(move |text, _, cx| {
                    let text = text.to_string();
                    hub.update(cx, |hub, cx| {
                        if let Some(view) = &mut hub.project {
                            view.address = text;
                        }
                        cx.notify();
                    })
                });
            section = section.child(address);
            if !view.address.trim().is_empty() {
                section = section.child(row(button("project-link", tr!("Link"))
                    .accent()
                    .on_click(cx.listener(|hub, _, _, cx| hub.link_address(cx)))));
            }
            section = section.child(row(button("project-folder", tr!("Use an existing clone…"))
                .on_click(cx.listener(|hub, _, _, cx| hub.choose_folder(cx, Self::use_folder)))));
            for (i, origin) in view.origins.iter().flatten().enumerate() {
                let (label, origin) = (tr!("Link %{name}", name = origin.repository.title()), origin.clone());
                section = section.child(div().flex_none().child(
                    Button::new(("project-origin", i)).stretch(true).disabled(view.busy).content(label).on_click(
                        cx.listener(move |hub, _, _, cx| {
                            let origin = origin.clone();
                            hub.link_project(cx, move |catalog, id| match &origin.folder {
                                Some(folder) => link_folder(catalog, id, folder).map(drop),
                                None => Ok(catalog.link(id, Some(&origin.repository))?),
                            })
                        }),
                    ),
                ));
            }
            if view.origins.as_ref().is_some_and(Vec::is_empty) {
                section = section.child(small(tr!("The container does not tell where it comes from.")));
            }
            if is_container && view.origins.is_none() {
                section = section.child(row(button("project-find", tr!("Find the repository"))
                    .on_click(cx.listener(|hub, _, _, cx| hub.ask_origins(cx)))));
            }
        }
        section = section.children(view.busy.then(|| ProgressRing::new("project-busy").size(px(16.0))));
        Some(section.children(view.error.clone().map(|e| div().text_color(hsla(colors.critical)).child(e))))
    }

    fn last_ide(&self, view: &ProjectView) -> Option<Ide> {
        let last = view.project.as_ref().and_then(|p| p.ide.as_deref());
        self.ides.iter().find(|i| Some(i.name) == last).or(self.ides.first()).cloned()
    }

    pub fn has_clone(&self, id: &str) -> bool {
        self.project.as_ref().is_some_and(|p| p.id == id && p.clone.is_some())
    }

    pub fn open_in_last_ide(&mut self, cx: &mut Context<Self>) {
        if let Some(ide) = self.project.as_ref().filter(|p| p.clone.is_some()).and_then(|p| self.last_ide(p)) {
            self.open_project(ide, cx);
        }
    }

    /// Opens the last IDE used for the project, or another one from the menu.
    fn ide_button(&self, view: &ProjectView, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let chosen = self.last_ide(view)?;
        let menu = MenuFlyout::new("project-ides").items(self.ides.iter().map(|ide| {
            let (hub, ide) = (cx.entity(), ide.clone());
            MenuFlyoutItem::new(ide.name)
                .on_click(move |_, cx| hub.update(cx, |hub, cx| hub.open_project(ide.clone(), cx)))
                .into()
        }));
        let hub = cx.entity();
        Some(
            div().flex().child(
                SplitButton::new("project-open")
                    .content(tr!("Open in %{name}", name = chosen.name))
                    .disabled(view.busy)
                    .flyout(menu)
                    .on_click(move |_, cx| hub.update(cx, |hub, cx| hub.open_project(chosen.clone(), cx))),
            ),
        )
    }
}

pub fn command(
    label: SharedString,
    cx: &mut Context<Hub>,
    run: impl Fn(&mut Hub, &mut Context<Hub>) + 'static,
) -> MenuFlyoutItemBase {
    let hub = cx.entity();
    MenuFlyoutItem::new(label).on_click(move |_, cx| hub.update(cx, |hub, cx| run(hub, cx))).into()
}
