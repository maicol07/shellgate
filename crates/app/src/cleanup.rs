//! The entries of the vault that the user may want to delete.

use std::collections::HashSet;

use crate::ui::{
    Button, CheckBox, ContentDialog, ContentDialogButton, ContentDialogResult, FontIcon, Header, ProgressRing, Screen,
    ScrollViewer,
};
use gpui::{AsyncApp, Context, IntoElement, ParentElement, SharedString, Styled, WeakEntity, div, prelude::*, px};
use shellgate_core::{Stale, Why};

use crate::{
    hub::{Colors, Hub, column, document, glyph, now, two_lines},
    text,
};

#[derive(Default)]
pub struct Cleanup {
    /// `None` until the first search ends.
    found: Option<Vec<Stale>>,
    searching: bool,
    chosen: HashSet<String>,
    confirming: bool,
}

impl Hub {
    pub fn search_stale(&mut self, cx: &mut Context<Self>) {
        let Some(catalog) = self.catalog.clone() else { return };
        self.cleanup.searching = true;
        let work = cx.background_spawn(async move {
            let listened = catalog.listen().map_err(|e| e.to_string().into());
            (catalog.stale(), listened.err())
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let (found, error) = work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.error = error.or(hub.error.take());
                hub.cleanup.chosen.retain(|id| found.iter().any(|s| s.item.id == *id));
                (hub.cleanup.found, hub.cleanup.searching) = (Some(found), false);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn cleanup_page(&self, colors: Colors, cx: &mut Context<Self>) -> Screen {
        let sources = self.sources(None);
        let busy = self.cleanup.searching || self.is_refreshing(&sources);
        let count = self.cleanup.chosen.len();
        let mut actions = div().flex().items_center().gap(px(8.0));
        if busy {
            actions = actions.child(ProgressRing::new("searching").size(px(16.0)));
        }
        let refreshed = sources.clone();
        actions = actions
            .child(
                Button::new("refresh-all")
                    .content(tr!("Refresh"))
                    .disabled(busy || sources.is_empty())
                    .on_click(cx.listener(move |hub, _, _, cx| hub.refresh(refreshed.clone(), cx))),
            )
            .child(
                Button::new("delete-stale")
                    .accent()
                    .content(tr!("Delete (%{count})", count = count))
                    .disabled(busy || count == 0)
                    .on_click(cx.listener(|hub, _, _, cx| {
                        hub.cleanup.confirming = true;
                        cx.notify();
                    })),
            );
        let intro = tr!("Entries that no longer lead anywhere, as of the last refresh. They are deleted only from \
            the vault: the remote systems do not change.");
        let mut out = column()
            .children(self.error_bar(cx))
            .children(self.refresh_errors(&sources))
            .child(div().text_color(colors.secondary).child(intro))
            .child(div().text_size(px(12.0)).text_color(colors.secondary).child(self.freshness(&sources)));
        let found = self.cleanup.found.as_deref().unwrap_or_default();
        if found.is_empty() && self.cleanup.found.is_some() {
            out = out.child(tr!("Nothing to delete."));
        }
        let readonly = found.iter().filter(|s| !s.item.editable).count();
        if readonly > 0 {
            let text =
                tr!("Read-only entries: %{count}. Add the vault in the settings to delete them.", count = readonly);
            out = out.child(div().text_color(colors.secondary).child(text));
        }
        let header =
            Header { title: tr!("Clean up vault"), actions: vec![actions.into_any_element()], ..Default::default() };
        document("cleanup", None, header, out.children(found.iter().map(|stale| self.stale_row(stale, colors, cx))))
    }

    fn stale_row(&self, stale: &Stale, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (item, hub, id) = (&stale.item, cx.entity(), stale.item.id.clone());
        let why = match &stale.why {
            Why::Gone => tr!("No longer exists"),
            Why::Duplicate(name) => tr!("Same as “%{name}”", name = name),
            Why::Silent(since) => {
                tr!("No answer since the first check, %{when}", when = text::ago(now().saturating_sub(*since)))
            }
        };
        let place = if item.group.is_empty() { why } else { format!("{why} · {}", item.group).into() };
        let check = CheckBox::new(SharedString::from(format!("stale/{id}")))
            .checked(self.cleanup.chosen.contains(&id))
            .disabled(!item.editable)
            .accessibility_label(item.name.clone())
            .min_w(px(0.0))
            .on_change(move |_, _, cx| {
                hub.update(cx, |hub, cx| {
                    if !hub.cleanup.chosen.remove(&id) {
                        hub.cleanup.chosen.insert(id.clone());
                    }
                    cx.notify();
                })
            });
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(8.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .child(div().flex_none().child(check))
            .child(FontIcon::new(glyph(item.kind)).font_size(16.0))
            .child(two_lines(item.name.clone(), place, colors).flex_1())
    }

    pub fn confirm_cleanup(&self, cx: &mut Context<Self>) -> ContentDialog {
        let hub = cx.entity();
        let found = self.cleanup.found.as_deref().unwrap_or_default();
        let names: Vec<String> = found
            .iter()
            .filter(|s| self.cleanup.chosen.contains(&s.item.id))
            .map(|s| format!("{} ({})", s.item.name, s.item.group))
            .collect();
        let list = div().flex().flex_col().children(names.iter().cloned());
        let height = (20.0 * names.len() as f32).clamp(20.0, 260.0);
        let content = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(tr!("They disappear from every device that uses the vault."))
            .child(div().h(px(height)).child(ScrollViewer::new("stale-names").size_full().child(list)));
        ContentDialog::new("confirm-cleanup")
            .open(self.cleanup.confirming)
            .title(if names.len() == 1 {
                tr!("Delete one entry?")
            } else {
                tr!("Delete %{count} entries?", count = names.len())
            })
            .content(content.into_any_element())
            .primary_button_text(tr!("Delete"))
            .close_button_text(tr!("Cancel"))
            .default_button(ContentDialogButton::Close)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    hub.cleanup.confirming = false;
                    if result == ContentDialogResult::Primary {
                        let ids: Vec<String> = hub.cleanup.chosen.iter().cloned().collect();
                        hub.change(move |c| c.delete_all(&ids).map(|()| None), text::edit_error, cx);
                    }
                    cx.notify();
                })
            })
    }
}
