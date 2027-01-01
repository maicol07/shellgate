//! Choosing the icon of a connection.

use std::sync::Arc;

use crate::ui::{Button, DropDownButton, MenuFlyout, MenuFlyoutItemBase, ProgressRing, TextBox, paint::hsla};
use gpui::{
    AsyncApp, Context, Image, ImageFormat, ParentElement, PathPromptOptions, SharedString, Styled, WeakEntity, div,
    prelude::*, px,
};
use shellgate_core::{Catalog, IconError, Item, Logos, Png, file_icon, page, repository_icon, site_icon};

use crate::{
    hub::Hub,
    pages::{form::Form, project::command},
    text,
    widgets::{Colors, logo},
};

/// The ways to find the logo of a site, as in the settings.
const PROVIDERS: [Logos; 3] = [Logos::Site, Logos::Google, Logos::DuckDuckGo];

#[derive(Default)]
pub struct IconChoice {
    /// What the choice is for. Empty for what is not in the vault yet.
    id: String,
    /// The address being written, when the user wants the icon of a site.
    site: Option<(Logos, String)>,
    busy: bool,
    error: Option<SharedString>,
    /// What a form will save: `Some(None)` is the usual icon.
    chosen: Option<Option<(Png, Arc<Image>)>>,
}

impl IconChoice {
    pub fn of(id: Option<&str>) -> Self {
        Self { id: id.unwrap_or_default().into(), ..Default::default() }
    }

    pub fn chosen(&self) -> Option<Option<Png>> {
        self.chosen.as_ref().map(|icon| icon.as_ref().map(|(png, _)| png.clone()))
    }
}

/// When an icon goes in the vault.
#[derive(Clone)]
enum Keep {
    /// At once, for this connection or project.
    Now(String),
    /// With the form that is open.
    WithForm,
}

fn image(png: &Png) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec()))
}

pub fn load(catalog: &Catalog, items: &[Item]) -> Vec<(String, Arc<Image>)> {
    let icon = |item: &Item| {
        let icon = catalog.icon(&item.id).or_else(|| catalog.logo(&item.id))?;
        Some((item.id.clone(), image(&icon)))
    };
    let others = catalog.other_icons().into_iter().map(|(id, icon)| (id, image(&icon)));
    items.iter().filter_map(icon).chain(others).collect()
}

impl Hub {
    /// Looks for the logos of the sites, after the user asked for what may give new ones.
    pub fn fetch_logos(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.logos_wanted) {
            return;
        }
        let Some(catalog) = self.catalog.clone() else { return };
        let work = cx.background_spawn(async move { catalog.fetch_logos() });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = work.await;
            let _ = hub.update(cx, |hub, cx| {
                match result {
                    Ok(true) => hub.reload(cx),
                    Ok(false) => {}
                    Err(error) => hub.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The state of a choice, if what it is about is still there.
    fn icon_choice(&mut self, keep: &Keep) -> Option<&mut IconChoice> {
        match keep {
            Keep::WithForm => self.form.as_mut().map(Form::icon_mut),
            Keep::Now(_) => {
                let id = self.selected.as_deref();
                if id != Some(&self.icon.id) {
                    self.icon = IconChoice::of(id);
                }
                Some(&mut self.icon)
            }
        }
    }

    /// Finds an icon in the background, then keeps it.
    fn choose_icon(
        &mut self,
        keep: Keep,
        find: impl FnOnce() -> Result<Option<Png>, IconError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(catalog) = self.catalog.clone() else { return };
        let Some(choice) = self.icon_choice(&keep) else { return };
        (choice.busy, choice.error) = (true, None);
        let (id, kept) = (choice.id.clone(), keep.clone());
        let work = cx.background_spawn(async move {
            let icon = find()?;
            if let Keep::Now(target) = kept {
                catalog.set_icon(&target, icon.as_ref())?;
            }
            Ok(icon)
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: Result<Option<Png>, IconError> = work.await;
            let _ = hub.update(cx, |hub, cx| {
                if result.is_ok() && matches!(keep, Keep::Now(_)) {
                    hub.reload(cx);
                    hub.sync(cx);
                }
                // The user may be looking at something else.
                if let Some(choice) = hub.icon_choice(&keep).filter(|c| c.id == id && c.busy) {
                    choice.busy = false;
                    match result {
                        Err(error) => choice.error = Some(text::icon_error(&error)),
                        Ok(icon) => {
                            choice.site = None;
                            if matches!(keep, Keep::WithForm) {
                                choice.chosen = Some(icon.map(|png| (png.clone(), image(&png))));
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_icon_file(&mut self, keep: Keep, cx: &mut Context<Self>) {
        let Some(id) = self.icon_choice(&keep).map(|c| c.id.clone()) else { return };
        let options = PathPromptOptions { files: true, directories: false, multiple: false, prompt: None };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let Ok(Ok(Some(mut files))) = chosen.await else { return };
            let _ = hub.update(cx, |hub, cx| {
                let is_same = hub.icon_choice(&keep).is_some_and(|c| c.id == id);
                if let Some(file) = files.pop().filter(|_| is_same) {
                    hub.choose_icon(keep, move || file_icon(&file).map(Some), cx);
                }
            });
        })
        .detach();
    }

    /// The icon of a connection, kept as soon as it is found.
    pub fn icon_section(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let catalog = self.catalog.as_ref().filter(|c| c.is_linkable(&item.id))?;
        let default = IconChoice::default();
        let choice = if self.icon.id == item.id { &self.icon } else { &default };
        let mut menu = Vec::new();
        if let Some((repository, _)) = catalog.repository(&item.id) {
            let (repository, target) = (repository.clone(), catalog.repository_owner(&item.id));
            menu.push(command(tr!("From the repository"), cx, move |hub, cx| {
                let repository = repository.clone();
                hub.choose_icon(Keep::Now(target.clone()), move || repository_icon(&repository).map(Some), cx);
            }));
        }
        for (port, local) in self.ports.of(&item.id) {
            let (id, address) = (item.id.clone(), page(port, local));
            menu.push(command(tr!("From the site on port %{port}", port = port), cx, move |hub, cx| {
                let address = address.clone();
                hub.choose_icon(Keep::Now(id.clone()), move || site_icon(&address).map(Some), cx);
            }));
        }
        let has_icon = catalog.icon(&item.id).is_some();
        Some(self.icon_picker(choice, Keep::Now(item.id.clone()), menu, has_icon, colors, cx))
    }

    /// The icon of what a form changes, kept when the form is saved.
    pub fn form_icon(&self, form: &Form, cx: &mut Context<Self>) -> gpui::Div {
        let (choice, colors) = (form.icon(), Colors::of(cx));
        let shown = match &choice.chosen {
            Some(chosen) => chosen.as_ref().map(|(_, image)| image),
            None => self.icons.get(&choice.id),
        };
        let has_icon = match &choice.chosen {
            Some(chosen) => chosen.is_some(),
            None => self.catalog.as_ref().is_some_and(|c| c.icon(&choice.id).is_some()),
        };
        let picker = self.icon_picker(choice, Keep::WithForm, Vec::new(), has_icon, colors, cx);
        let row = div().flex().gap(px(12.0)).children(shown.map(|icon| logo(icon, 32.0)));
        div().px(px(24.0)).pb(px(24.0)).child(row.child(picker.flex_1().min_w(px(0.0))))
    }

    fn icon_picker(
        &self,
        choice: &IconChoice,
        keep: Keep,
        mut menu: Vec<MenuFlyoutItemBase>,
        has_icon: bool,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        // A tab and a form can be on the screen together.
        let place = usize::from(matches!(keep, Keep::WithForm));
        let known = self.selected.as_ref().and_then(|id| self.items().iter().find(|i| i.id == *id)?.site.clone());
        for provider in PROVIDERS {
            let label = match provider {
                Logos::Google => tr!("From Google…"),
                Logos::DuckDuckGo => tr!("From DuckDuckGo…"),
                Logos::Site | Logos::Off => tr!("From a site…"),
            };
            let (keep, known) = (keep.clone(), known.clone().unwrap_or_default());
            menu.push(command(label, cx, move |hub, cx| {
                if let Some(choice) = hub.icon_choice(&keep) {
                    (choice.site, choice.error) = (Some((provider, known.clone())), None);
                }
                cx.notify();
            }));
        }
        let from_file = keep.clone();
        menu.push(command(tr!("From a file…"), cx, move |hub, cx| hub.choose_icon_file(from_file.clone(), cx)));
        if has_icon {
            let keep = keep.clone();
            menu.push(command(tr!("Usual icon"), cx, move |hub, cx| hub.choose_icon(keep.clone(), || Ok(None), cx)));
        }
        let button = DropDownButton::new(("icon", place))
            .content(tr!("Icon"))
            .disabled(choice.busy)
            .flyout(MenuFlyout::new(("icon-menu", place)).items(menu));
        let mut row = div().flex().items_center().gap(px(8.0)).child(button);
        if choice.busy {
            row = row.child(ProgressRing::new(("icon-busy", place)));
        }
        let mut section = div().flex().flex_col().gap(px(8.0)).child(row);
        if let Some((provider, site)) = &choice.site {
            let (hub, edited) = (cx.entity(), keep.clone());
            let address = TextBox::new(("icon-site", place))
                .text(site.clone())
                .placeholder("example.com")
                .accessibility_label(tr!("Address of the site"))
                .on_text_changed(move |text, _, cx| {
                    let text = text.to_string();
                    hub.update(cx, |hub, cx| {
                        if let Some((_, site)) = hub.icon_choice(&edited).and_then(|c| c.site.as_mut()) {
                            *site = text;
                        }
                        cx.notify();
                    })
                });
            let (provider, site) = (*provider, site.clone());
            let use_it = Button::new(("icon-use", place))
                .disabled(choice.busy || site.trim().is_empty())
                .content(tr!("Use"))
                .on_click(cx.listener(move |hub, _, _, cx| {
                    let site = site.clone();
                    hub.choose_icon(keep.clone(), move || provider.icon(&site).map(Some), cx);
                }));
            let field = div().flex_1().min_w(px(0.0)).child(address);
            section = section.child(div().flex().items_center().gap(px(8.0)).child(field).child(use_it));
        }
        section.children(choice.error.clone().map(|e| div().text_color(hsla(colors.critical)).child(e)))
    }
}
