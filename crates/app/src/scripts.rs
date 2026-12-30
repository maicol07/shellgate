//! Opening a terminal in another way, and running the scripts of the vault.

use gpui::{App, Context, IntoElement, ParentElement, SharedString, Styled, div, px};
use gpui_winui::{
    Button, ContentDialog, ContentDialogButton, ContentDialogResult, DropDownButton, FlyoutPlacementMode, FontIcon,
    MenuFlyout, MenuFlyoutItem, MenuFlyoutItemBase, ScrollViewer, ToggleSplitButton, ToolTip, ToolTipExt,
    icons::glyphs, paint::hsla, theme::Thickness,
};
use shellgate_core::{Entrance, Item, Kind, run_in_terminal, visible};

use crate::{
    hub::{Colors, Hub, icon_button},
    tabs::labelled,
};

const SHELLS: [&str; 4] = ["bash", "zsh", "fish", "sh"];

impl Hub {
    /// The other ways to open a terminal, which only systems other than Windows understand.
    pub fn terminal_entries(&self, item: &Item, cx: &mut Context<Self>) -> Vec<MenuFlyoutItemBase> {
        if item.kind == Kind::Local {
            return Vec::new();
        }
        let root = (tr!("As root"), Entrance { sudo: true, shell: None });
        let shells = SHELLS.map(|s| (SharedString::from(s), Entrance { sudo: false, shell: Some(s.into()) }));
        let menu = std::iter::once(root).chain(shells).map(|(label, entrance)| {
            let (hub, item) = (cx.entity(), item.clone());
            MenuFlyoutItem::new(label)
                .on_click(move |_, cx| hub.update(cx, |hub, cx| hub.open(&item, &entrance, cx)))
                .into()
        });
        menu.collect()
    }

    fn terminal_menu(&self, item: &Item, cx: &mut Context<Self>) -> Option<MenuFlyout> {
        let menu = self.terminal_entries(item, cx);
        (!menu.is_empty()).then(|| MenuFlyout::new("open-menu").items(menu))
    }

    /// A split button as light as the other icons of a line. The keyboard has the line itself.
    pub fn terminal_icons(&self, item: &Item, cx: &mut Context<Self>) -> gpui::Div {
        let chosen = item.clone();
        let open = icon_button("terminal", glyphs::COMMAND_PROMPT, tr!("Open terminal"))
            .tab_stop(false)
            .on_click(cx.listener(move |hub, _, _, cx| hub.open(&chosen, &Entrance::default(), cx)));
        let more = self.terminal_menu(item, cx).map(|menu| {
            menu.placement(FlyoutPlacementMode::BottomEdgeAlignedRight).target(|handle, _, _| {
                let handle = handle.clone();
                let label = tr!("Other ways to open a terminal");
                Button::new("terminal-more")
                    .subtle()
                    .tab_stop(false)
                    .padding(Thickness::new(4.0, 5.0, 4.0, 6.0))
                    .accessibility_label(label.clone())
                    .content(FontIcon::new(glyphs::CHEVRON_DOWN).font_size(10.0).into_any_element())
                    .on_click(move |_, window, cx| handle.show(window, cx))
                    .tool_tip("terminal-more-tip", ToolTip::new(label))
            })
        });
        div().flex().items_center().child(open).children(more)
    }

    pub fn terminal_button(&self, item: &Item, cx: &mut Context<Self>) -> gpui::Div {
        let (hub, chosen) = (cx.entity(), item.clone());
        let open = move |cx: &mut App| hub.update(cx, |hub, cx| hub.open(&chosen, &Entrance::default(), cx));
        let label = tr!("Open terminal");
        let content = labelled(glyphs::COMMAND_PROMPT, label.clone());
        let blocked = item.blocked.is_some();
        let Some(menu) = self.terminal_menu(item, cx) else {
            let button = Button::new("open").accent().disabled(blocked).accessibility_label(label).content(content);
            return div().flex().child(button.on_click(move |_, _, cx| open(cx)));
        };
        // Always checked: the library has no accent style for a `SplitButton`.
        let button = ToggleSplitButton::new("open")
            .checked(true)
            .disabled(blocked)
            .accessibility_label(label)
            .content(content)
            .flyout(menu)
            .on_click(move |_, cx| open(cx));
        div().flex().child(button)
    }

    pub fn script_entries(&self, item: &Item, cx: &mut Context<Self>) -> Vec<MenuFlyoutItemBase> {
        let Some(route) = self.catalog.as_ref().and_then(|c| c.route(&item.id).ok()) else { return Vec::new() };
        // Scripts for another kind of shell cannot run there.
        let scripts = self.scripts.iter().filter(|s| s.command(&route).is_ok());
        let entries = scripts.map(|script| {
            let (hub, chosen) = (cx.entity(), (item.clone(), script.clone()));
            MenuFlyoutItem::new(script.name.clone())
                .on_click(move |_, cx| {
                    hub.update(cx, |hub, cx| {
                        hub.running = Some(chosen.clone());
                        cx.notify();
                    })
                })
                .into()
        });
        entries.collect()
    }

    pub fn scripts_button(&self, item: &Item, cx: &mut Context<Self>) -> Option<DropDownButton> {
        let menu = self.script_entries(item, cx);
        if menu.is_empty() {
            return None;
        }
        let button = DropDownButton::new("scripts").content(tr!("Run a script"));
        Some(button.flyout(MenuFlyout::new("scripts-menu").items(menu)))
    }

    /// Always shows what is going to run: others may be able to change the scripts of a vault.
    pub fn confirm_script(&self, colors: Colors, cx: &mut Context<Self>) -> ContentDialog {
        let hub = cx.entity();
        let (title, text, production) = match &self.running {
            Some((item, script)) => (
                tr!("Run “%{script}” on “%{name}”?", script = script.name, name = item.name),
                visible(&script.text),
                item.production,
            ),
            None => (SharedString::default(), String::new(), false),
        };
        let height = (18.0 * text.lines().count() as f32 + 16.0).min(260.0);
        let lines = text.lines().map(|l| div().min_h(px(18.0)).child(l.to_string())).collect::<Vec<_>>();
        let code = div()
            .h(px(height))
            .rounded(px(4.0))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .font_family("Cascadia Mono")
            .text_size(px(12.0))
            .child(ScrollViewer::new("script-text").size_full().child(div().p(px(8.0)).children(lines)));
        let warning = |text: SharedString| div().text_color(hsla(colors.critical)).child(text);
        let content = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_color(colors.primary)
            .children(production.then(|| warning(tr!("This is a production system."))))
            .child(tr!("Whoever can write in the vault can change this script: read it before running it."))
            .child(code);
        ContentDialog::new("confirm-script")
            .open(self.running.is_some())
            .title(title)
            .content(content.into_any_element())
            .primary_button_text(tr!("Run"))
            .close_button_text(tr!("Cancel"))
            .default_button(ContentDialogButton::Close)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    let chosen = hub.running.take().filter(|_| result == ContentDialogResult::Primary);
                    if let (Some((item, script)), Some(catalog)) = (chosen, &hub.catalog) {
                        // The terminal reads the vault again, and a synchronization may have changed it.
                        hub.error = match catalog.scripts().contains(&script) {
                            true => {
                                run_in_terminal(catalog.workspace(), &item, &script).err().map(|e| e.to_string().into())
                            }
                            false => Some(tr!("The script changed in the meantime: read it again.")),
                        };
                    }
                    cx.notify();
                })
            })
    }
}
