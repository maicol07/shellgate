//! Choosing the icon of a connection.

use std::sync::Arc;

use gpui::{
    AsyncApp, Context, Image, ImageFormat, ParentElement, SharedString, Styled, WeakEntity, div, prelude::*, px,
};
use gpui_winui::{Button, DropDownButton, MenuFlyout, ProgressRing, TextBox, paint::hsla};
use shellgate_core::{Catalog, IconError, Item, Png, page, repository_icon, site_icon};

use crate::{
    hub::{Colors, Hub},
    project::command,
    text,
};

#[derive(Default)]
pub struct IconChoice {
    /// The connection that the choice is for.
    id: String,
    /// The address being written, when the user wants the icon of a site.
    site: Option<String>,
    busy: bool,
    error: Option<SharedString>,
}

pub fn load(catalog: &Catalog, items: &[Item]) -> Vec<(String, Arc<Image>)> {
    let icon = |item: &Item| {
        let icon = catalog.icon(&item.id).or_else(|| catalog.logo(&item.id))?;
        let image = Image::from_bytes(ImageFormat::Png, icon.to_vec());
        Some((item.id.clone(), Arc::new(image)))
    };
    items.iter().filter_map(icon).collect()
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

    /// Finds an icon in the background, then keeps it in the vault for `target`.
    fn choose_icon(
        &mut self,
        target: String,
        find: impl FnOnce() -> Result<Option<Png>, IconError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(catalog) = self.catalog.clone() else { return };
        let site = self.icon.site.take();
        let id = self.selected.clone().unwrap_or_default();
        self.icon = IconChoice { id: id.clone(), site, busy: true, error: None };
        let work = cx.background_spawn(async move { Ok(catalog.set_icon(&target, find()?.as_ref())?) });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: Result<(), IconError> = work.await;
            let _ = hub.update(cx, |hub, cx| {
                let error = result.err().map(|e| text::icon_error(&e));
                if error.is_none() {
                    hub.reload(cx);
                    hub.sync(cx);
                }
                if hub.icon.id == id {
                    let site = hub.icon.site.take().filter(|_| error.is_some());
                    hub.icon = IconChoice { id, site, busy: false, error };
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn icon_section(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let catalog = self.catalog.as_ref().filter(|c| c.is_linkable(&item.id))?;
        let default = IconChoice::default();
        let choice = if self.icon.id == item.id { &self.icon } else { &default };
        let mut menu = Vec::new();
        if let Some((repository, _)) = catalog.repository(&item.id) {
            let (repository, target) = (repository.clone(), catalog.repository_owner(&item.id));
            menu.push(command(tr!("From the repository"), cx, move |hub, cx| {
                let repository = repository.clone();
                hub.choose_icon(target.clone(), move || repository_icon(&repository).map(Some), cx);
            }));
        }
        for (port, local) in self.ports.of(&item.id) {
            let (id, address) = (item.id.clone(), page(port, local));
            menu.push(command(tr!("From the site on port %{port}", port = port), cx, move |hub, cx| {
                let address = address.clone();
                hub.choose_icon(id.clone(), move || site_icon(&address).map(Some), cx);
            }));
        }
        let id = item.id.clone();
        menu.push(command(tr!("From a site…"), cx, move |hub, cx| {
            hub.icon = IconChoice { id: id.clone(), site: Some(String::new()), ..Default::default() };
            cx.notify();
        }));
        if catalog.icon(&item.id).is_some() {
            let id = item.id.clone();
            menu.push(command(tr!("Usual icon"), cx, move |hub, cx| hub.choose_icon(id.clone(), || Ok(None), cx)));
        }
        let button = DropDownButton::new("icon")
            .content(tr!("Icon"))
            .disabled(choice.busy)
            .flyout(MenuFlyout::new("icon-menu").items(menu));
        let mut row = div().flex().items_center().gap(px(8.0)).child(button);
        if choice.busy {
            row = row.child(ProgressRing::new("icon-busy").size(px(16.0)));
        }
        let mut section = div().flex().flex_col().gap(px(8.0)).child(row);
        if let Some(site) = &choice.site {
            let hub = cx.entity();
            let address = TextBox::new("icon-site")
                .text(site.clone())
                .placeholder("example.com")
                .accessibility_label(tr!("Address of the site"))
                .on_text_changed(move |text, _, cx| {
                    let text = text.to_string();
                    hub.update(cx, |hub, cx| {
                        hub.icon.site = Some(text);
                        cx.notify();
                    })
                });
            let (id, site) = (item.id.clone(), site.clone());
            let use_it = Button::new("icon-use")
                .disabled(choice.busy || site.trim().is_empty())
                .content(tr!("Use"))
                .on_click(cx.listener(move |hub, _, _, cx| {
                    let site = site.clone();
                    hub.choose_icon(id.clone(), move || site_icon(&site).map(Some), cx);
                }));
            let field = div().flex_1().min_w(px(0.0)).child(address);
            section = section.child(div().flex().items_center().gap(px(8.0)).child(field).child(use_it));
        }
        Some(section.children(choice.error.clone().map(|e| div().text_color(hsla(colors.critical)).child(e))))
    }
}
