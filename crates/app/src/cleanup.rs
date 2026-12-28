//! The entries of the vault that the user may want to delete.

use std::collections::HashSet;

use gpui::{AsyncApp, Context, IntoElement, ParentElement, SharedString, Styled, WeakEntity, div, prelude::*, px};
use gpui_winui::{
    Button, CheckBox, ContentDialog, ContentDialogButton, ContentDialogResult, FontIcon, ProgressRing, ScrollViewer,
};
use shellgate_core::{Stale, Why};

use crate::{
    hub::{Colors, Hub, glyph, now, page, two_lines},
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
            let listened = catalog.listen().map_err(|e| e.to_string());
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

    pub fn cleanup_page(&self, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
                    .content("Aggiorna lo stato")
                    .disabled(busy || sources.is_empty())
                    .on_click(cx.listener(move |hub, _, _, cx| hub.refresh(refreshed.clone(), cx))),
            )
            .child(
                Button::new("delete-stale")
                    .accent()
                    .content(format!("Elimina ({count})"))
                    .disabled(busy || count == 0)
                    .on_click(cx.listener(|hub, _, _, cx| {
                        hub.cleanup.confirming = true;
                        cx.notify();
                    })),
            );
        let intro = "Voci che non portano più da nessuna parte, secondo l'ultimo aggiornamento dello stato. \
            Si eliminano solo dal vault: i sistemi remoti non cambiano.";
        let mut out = page("Pulizia del vault", Some(actions))
            .children(self.error_bar(cx))
            .children(self.refresh_errors(&sources))
            .child(div().text_color(colors.secondary).child(intro))
            .child(div().text_size(px(12.0)).text_color(colors.secondary).child(self.freshness(&sources)));
        let found = self.cleanup.found.as_deref().unwrap_or_default();
        if found.is_empty() && self.cleanup.found.is_some() {
            out = out.child("Nessuna voce da eliminare.");
        }
        let readonly = found.iter().filter(|s| !s.item.editable).count();
        if readonly > 0 {
            let text =
                format!("{readonly} voci sono in sola lettura: per eliminarle aggiungi il vault dalle impostazioni.");
            out = out.child(div().text_color(colors.secondary).child(text));
        }
        out.children(found.iter().map(|stale| self.stale_row(stale, colors, cx)))
    }

    fn stale_row(&self, stale: &Stale, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (item, hub, id) = (&stale.item, cx.entity(), stale.item.id.clone());
        let why = match &stale.why {
            Why::Gone => "Non esiste più".into(),
            Why::Duplicate(name) => format!("Uguale a «{name}»"),
            Why::Silent(since) => {
                format!("Non risponde dal primo controllo, {}", text::ago(now().saturating_sub(*since)))
            }
        };
        let place = if item.group.is_empty() { why } else { format!("{why} · {}", item.group) };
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
            .child("Spariscono da tutti i dispositivi che usano il vault.")
            .child(div().h(px(height)).child(ScrollViewer::new("stale-names").size_full().child(list)));
        ContentDialog::new("confirm-cleanup")
            .open(self.cleanup.confirming)
            .title(if names.len() == 1 {
                "Eliminare una voce?".into()
            } else {
                format!("Eliminare {} voci?", names.len())
            })
            .content(content.into_any_element())
            .primary_button_text("Elimina")
            .close_button_text("Annulla")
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
