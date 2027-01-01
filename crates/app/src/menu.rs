//! The menu of a line of the list, with the right button or the keyboard.

use std::{cell::RefCell, rc::Rc};

use crate::ui::{
    FlyoutHandle, MenuFlyout, MenuFlyoutItem, MenuFlyoutItemBase, MenuFlyoutSeparator, MenuFlyoutSubItem,
    ToggleMenuFlyoutItem,
    icons::{Glyph, glyphs},
};
use gpui::{
    Context, IntoElement, MouseButton, ParentElement, Pixels, Point, SharedString, Styled, Window, div, prelude::*,
};
use shellgate_core::{Action, Catalog, Entrance, Item, Named};

use crate::{branches::Line, hub::Hub, pages::details::exec_command, text};

/// One menu for all the lines: it is filled when it opens.
#[derive(Default)]
pub struct LineMenu {
    line: Option<Line>,
    handle: Rc<RefCell<Option<FlyoutHandle>>>,
}

fn entry(
    icon: Glyph,
    label: SharedString,
    is_enabled: bool,
    cx: &mut Context<Hub>,
    run: impl Fn(&mut Hub, &mut Context<Hub>) + 'static,
) -> MenuFlyoutItemBase {
    let hub = cx.entity();
    let entry = MenuFlyoutItem::new(label).icon(icon).disabled(!is_enabled);
    entry.on_click(move |_, cx| hub.update(cx, |hub, cx| run(hub, cx))).into()
}

impl Hub {
    pub fn open_menu(&mut self, line: Line, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.menu.line = Some(line);
        let handle = self.menu.handle.borrow().clone();
        if let Some(handle) = handle {
            handle.show_at(at, window, cx);
        }
        cx.notify();
    }

    /// Where the list starts in the window.
    pub fn menu_origin(&self, cx: &Context<Self>) -> Option<Point<Pixels>> {
        Some(self.menu.handle.borrow().as_ref()?.target_bounds(cx)?.origin)
    }

    /// Opens the menu of a line with the right button.
    pub fn with_menu<E: InteractiveElement>(&self, element: E, line: Line, cx: &mut Context<Self>) -> E {
        element.on_mouse_up(
            MouseButton::Right,
            cx.listener(move |hub, event: &gpui::MouseUpEvent, window, cx| {
                cx.stop_propagation();
                hub.open_menu(line.clone(), event.position, window, cx);
            }),
        )
    }

    pub fn line_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let slot = self.menu.handle.clone();
        let entries = self.menu.line.as_ref().map(|line| self.menu_entries(line, cx)).unwrap_or_default();
        let menu = MenuFlyout::new("line-menu").items(entries).target(move |handle, _, _| {
            slot.replace(Some(handle.clone()));
            div().size_0()
        });
        div().absolute().top_0().left_0().child(menu)
    }

    fn menu_entries(&self, line: &Line, cx: &mut Context<Self>) -> Vec<MenuFlyoutItemBase> {
        let fold = line.fold.clone().map(|(key, open)| {
            let (icon, label) =
                if open { (glyphs::CHEVRON_UP, tr!("Collapse")) } else { (glyphs::CHEVRON_DOWN, tr!("Expand")) };
            entry(icon, label, true, cx, move |hub, cx| {
                hub.tree.set(key.clone(), !open);
                cx.notify();
            })
        });
        let Some(item) = &line.item else {
            let own = self.editable_category(line.id()).map(|c| self.category_entries(c, cx)).unwrap_or_default();
            return fold.into_iter().chain(own).chain(self.group_entries(line.id(), cx)).collect();
        };
        let groups = [
            self.opening(item, cx),
            self.changing(item, cx),
            fold.into_iter().chain(self.telling(item, cx)).collect(),
            self.editing(item, cx),
        ];
        let mut out = Vec::new();
        for group in groups.into_iter().filter(|g| !g.is_empty()) {
            if !out.is_empty() {
                out.push(MenuFlyoutSeparator.into());
            }
            out.extend(group);
        }
        out
    }

    fn category_entries(&self, category: Named, cx: &mut Context<Self>) -> Vec<MenuFlyoutItemBase> {
        let id = category.id.clone();
        let edit = entry(glyphs::EDIT, tr!("Edit category"), true, cx, move |hub, cx| hub.edit_category(&id, cx));
        let delete = (!Catalog::is_default_category(&category.id)).then(|| {
            entry(glyphs::DELETE, tr!("Delete category"), true, cx, move |hub, cx| {
                hub.remove_category(category.clone(), cx)
            })
        });
        std::iter::once(edit).chain(delete).collect()
    }

    /// The default identity of the instances of an AWS profile.
    fn group_entries(&self, id: &str, cx: &mut Context<Self>) -> Option<MenuFlyoutItemBase> {
        let catalog = self.catalog.as_ref()?;
        let identities = catalog.identities_for_group(id);
        if identities.is_empty() {
            return None;
        }
        let chosen = catalog.group_identity(id);
        let none = (None, tr!("That of the category"));
        let choices = identities.into_iter().map(|i| (Some(i.id), SharedString::from(i.name)));
        let choices = std::iter::once(none).chain(choices).map(|(identity, name)| {
            let (hub, id) = (cx.entity(), id.to_string());
            let is_chosen = identity.as_deref() == chosen;
            let choice = ToggleMenuFlyoutItem::new(name).checked(is_chosen).on_change(move |_, _, cx| {
                let (id, identity) = (id.clone(), identity.clone());
                hub.update(cx, |hub, cx| {
                    let selected = hub.selected.clone();
                    let work = move |c: &Catalog| c.set_group_identity(&id, identity.as_deref()).map(|()| selected);
                    hub.change(work, text::edit_error, cx);
                })
            });
            choice.into()
        });
        let choices: Vec<MenuFlyoutItemBase> = choices.collect();
        let label = tr!("Default identity of the EC2 instances");
        Some(MenuFlyoutSubItem::new(label).icon(glyphs::CONTACT).items(choices).into())
    }

    fn opening(&self, item: &Item, cx: &mut Context<Self>) -> Vec<MenuFlyoutItemBase> {
        let mut out = Vec::new();
        if item.blocked.is_none() {
            let chosen = item.clone();
            out.push(entry(glyphs::COMMAND_PROMPT, tr!("Open terminal"), true, cx, move |hub, cx| {
                hub.open(&chosen, &Entrance::default(), cx)
            }));
            let others = self.terminal_entries(item, cx);
            if !others.is_empty() {
                out.push(MenuFlyoutSubItem::new(tr!("Other ways to open a terminal")).items(others).into());
            }
        }
        for (_, icon, label, part) in crate::pages::details::parts(item) {
            let item = item.clone();
            out.push(entry(icon, label, true, cx, move |hub, cx| hub.open_tab(&item, part, cx)));
        }
        out
    }

    /// What changes the system. Each one asks for a confirmation, or shows what it runs, where the buttons do.
    fn changing(&self, item: &Item, cx: &mut Context<Self>) -> Vec<MenuFlyoutItemBase> {
        let actions = item.actions.iter().copied().filter(|a| !matches!(a, Action::Scale(_)));
        let is_free = self.acting.is_none();
        let mut out: Vec<_> = actions
            .map(|action| {
                let item = item.clone();
                entry(text::action_glyph(action), text::action(action), is_free, cx, move |hub, cx| {
                    hub.request(item.clone(), action, cx)
                })
            })
            .collect();
        let scripts = self.script_entries(item, cx);
        if !scripts.is_empty() {
            out.push(MenuFlyoutSubItem::new(tr!("Run a script")).icon(glyphs::CODE).items(scripts).into());
        }
        out
    }

    fn telling(&self, item: &Item, cx: &mut Context<Self>) -> Vec<MenuFlyoutItemBase> {
        let command = exec_command(item);
        let copy = entry(glyphs::COPY, tr!("Copy command"), item.blocked.is_none(), cx, move |_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(command.clone()));
        });
        let (hub, id) = (cx.entity(), item.id.clone());
        let agents = ToggleMenuFlyoutItem::new(tr!("Visible to AI agents"))
            .icon(glyphs::ROBOT)
            .checked(self.agents.allowed.contains(&item.id))
            .on_change(move |on, _, cx| hub.update(cx, |hub, cx| hub.allow_agents(std::slice::from_ref(&id), on, cx)));
        vec![copy, agents.into()]
    }

    fn editing(&self, item: &Item, cx: &mut Context<Self>) -> Vec<MenuFlyoutItemBase> {
        if !item.editable {
            return Vec::new();
        }
        let (id, deleting) = (item.id.clone(), item.clone());
        vec![
            entry(glyphs::EDIT, tr!("Edit"), true, cx, move |hub, cx| hub.edit_item(&id, cx)),
            entry(glyphs::DELETE, tr!("Delete"), true, cx, move |hub, cx| {
                hub.deleting = Some(deleting.clone());
                cx.notify();
            }),
        ]
    }
}
