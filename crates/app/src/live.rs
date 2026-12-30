//! Refreshes of AWS, Kubernetes and Docker, and actions on what they contain.

use std::{collections::BTreeSet, time::Duration};

use gpui::{AsyncApp, Context, IntoElement, ParentElement, SharedString, Styled, WeakEntity, div, prelude::*, px};
use gpui_winui::{
    Button, ContentDialog, ContentDialogButton, ContentDialogResult, InfoBar, InfoBarSeverity, NumberBox,
};
use shellgate_core::{Action, Item, Kind, is_signing_in, refresh};

use crate::{
    hub::{Colors, Hub, IconButton, icon_button, now},
    text,
};

/// Each refresh may start a program that gives credentials, so it is not more frequent.
const EVERY: Duration = Duration::from_secs(300);
/// How often to look for old answers: soon after the user comes back to the window.
const LOOK: Duration = Duration::from_secs(15);
/// When to look again after an action, whose effect is not immediate.
const AFTER: [Duration; 3] = [Duration::ZERO, Duration::from_secs(5), Duration::from_secs(15)];

/// The refreshes of a source since the program started.
#[derive(Default)]
pub struct Source {
    pub running: bool,
    pub error: Option<SharedString>,
}

/// An action to confirm, or its result.
pub struct Request {
    pub item: Item,
    pub action: Action,
}

impl Hub {
    /// Asks again the sources with an old answer, if the setting allows it.
    ///
    /// Those that the user never refreshed may ask for an approval, and nobody would know why. Those that failed wait
    /// for the user, or they would open a page in the browser every time.
    pub fn refresh_old(&mut self, cx: &mut Context<Self>) {
        let Some(catalog) = self.catalog.as_ref().filter(|_| self.settings.auto_refresh) else { return };
        if cx.active_window().is_none() {
            return;
        }
        let is_old = |id: &String| {
            catalog.refreshed(id).is_some_and(|time| now().saturating_sub(time) >= EVERY.as_secs())
                && self.live.get(id).is_none_or(|s| !s.running && s.error.is_none())
        };
        let sources: Vec<String> = catalog.sources().into_iter().map(|(id, _)| id).filter(is_old).collect();
        if !sources.is_empty() {
            self.refresh(sources, cx);
        }
    }

    pub fn refresh_forever(cx: &mut Context<Self>) {
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(LOOK).await;
                if hub.update(cx, |hub, cx| hub.refresh_old(cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn refresh(&mut self, sources: Vec<String>, cx: &mut Context<Self>) {
        let Some(catalog) = self.catalog.clone() else { return };
        for source in sources {
            let state = self.live.entry(source.clone()).or_default();
            if std::mem::replace(&mut state.running, true) {
                continue;
            }
            let (catalog, asked) = (catalog.clone(), source.clone());
            let work = cx.background_spawn(async move { refresh(&catalog, &asked).map_err(|e| text::live_error(&e)) });
            cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
                let result = work.await;
                let _ = hub.update(cx, |hub, cx| {
                    hub.live.insert(source, Source { running: false, error: result.err() });
                    // One reading of the vault is enough for sources that end together.
                    if !hub.live.values().any(|s| s.running) {
                        hub.logos_wanted = true;
                        hub.reload(cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// The sources of what a section shows.
    pub fn sources(&self, section: Option<Kind>) -> Vec<String> {
        let wanted = match section {
            Some(Kind::Service) => Some(Kind::Container),
            other => other,
        };
        let sources = self.catalog.iter().flat_map(|c| c.sources());
        sources.filter(|(_, kind)| wanted.is_none_or(|w| w == *kind)).map(|(id, _)| id).collect()
    }

    pub fn is_refreshing(&self, sources: &[String]) -> bool {
        sources.iter().any(|s| self.live.get(s).is_some_and(|s| s.running))
    }

    /// How old the oldest answer is, or that some never came.
    pub fn freshness(&self, sources: &[String]) -> SharedString {
        let Some(catalog) = &self.catalog else { return SharedString::default() };
        if self.is_refreshing(sources) && is_signing_in() {
            return tr!("Sign in to AWS in the browser");
        }
        match sources.iter().map(|s| catalog.refreshed(s)).min().flatten() {
            Some(time) => tr!("Refreshed: %{when}", when = text::ago(now().saturating_sub(time))),
            None => tr!("Never refreshed, or only in part"),
        }
    }

    pub fn refresh_errors(&self, sources: &[String]) -> Option<InfoBar> {
        let catalog = self.catalog.as_ref()?;
        let errors: Vec<String> = sources
            .iter()
            .filter_map(|s| Some(format!("{}: {}", catalog.name(s), self.live.get(s)?.error.as_ref()?)))
            .collect();
        (!errors.is_empty()).then(|| {
            InfoBar::new("refresh-errors")
                .severity(InfoBarSeverity::Warning)
                .title(tr!("Could not refresh"))
                .message(errors.join("\n"))
                .closable(false)
                .open(true)
        })
    }

    /// The actions as icons, for where there is little room.
    pub fn action_icons(&self, item: &Item, cx: &mut Context<Self>) -> Vec<IconButton> {
        let actions = item.actions.iter().copied().filter(|a| !matches!(a, Action::Scale(_)));
        let icon = actions.map(|action| {
            let id = match action {
                Action::Start => "start",
                Action::Stop => "stop",
                Action::Restart => "restart",
                Action::Update | Action::Scale(_) => "update",
            };
            let item = item.clone();
            icon_button(id, text::action_glyph(action), text::action(action))
                .disabled(self.acting.is_some())
                .on_click(cx.listener(move |hub, _, _, cx| hub.request(item.clone(), action, cx)))
        });
        icon.collect()
    }

    pub fn action_buttons(&self, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let busy = self.acting.is_some();
        let mut row = div().flex().flex_wrap().gap(px(8.0));
        for (i, action) in item.actions.iter().copied().enumerate() {
            let label = match action {
                Action::Scale(_) => continue,
                other => text::action(other),
            };
            let item = item.clone();
            row = row.child(
                Button::new(("action", i))
                    .content(label)
                    .disabled(busy)
                    .on_click(cx.listener(move |hub, _, _, cx| hub.request(item.clone(), action, cx))),
            );
        }
        row.children(self.scale_box(item, cx))
    }

    /// The number of tasks of a service, if it can change.
    pub fn scale_box(&self, item: &Item, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let present = item.actions.iter().find_map(|a| if let Action::Scale(n) = a { Some(*n) } else { None })?;
        let wanted = self.scale.unwrap_or(present);
        let (hub, item) = (cx.entity(), item.clone());
        let number = NumberBox::new(SharedString::from(format!("scale/{}", item.id)))
            .header(tr!("Replicas"))
            .value(f64::from(wanted))
            .minimum(0.0)
            .maximum(1000.0)
            .on_value_changed(move |value, _, cx| {
                if !value.is_nan() {
                    hub.update(cx, |hub, cx| {
                        hub.scale = Some(value as u32);
                        cx.notify();
                    })
                }
            });
        let scale = Button::new("scale")
            .content(tr!("Scale"))
            .disabled(self.acting.is_some() || wanted == present)
            .on_click(cx.listener(move |hub, _, _, cx| hub.request(item.clone(), Action::Scale(wanted), cx)));
        Some(div().flex().items_end().gap(px(8.0)).child(number).child(scale))
    }

    pub fn request(&mut self, item: Item, action: Action, cx: &mut Context<Self>) {
        // Turning something off is never a surprise, and production even less so.
        let ask = action == Action::Stop || action == Action::Scale(0) || (item.production && action.interrupts());
        let request = Request { item, action };
        match ask {
            true => self.confirming = Some(request),
            false => self.act(request, cx),
        }
        cx.notify();
    }

    fn act(&mut self, request: Request, cx: &mut Context<Self>) {
        self.act_on(vec![request.item], request.action, cx);
    }

    /// Does the same thing to those that can, one after the other.
    pub fn act_on(&mut self, items: Vec<Item>, action: Action, cx: &mut Context<Self>) {
        let Some(catalog) = self.catalog.clone() else { return };
        let can = |i: &Item| i.actions.iter().any(|a| std::mem::discriminant(a) == std::mem::discriminant(&action));
        let items: Vec<Item> = items.into_iter().filter(can).collect();
        let Some(first) = items.first() else { return };
        (self.acting, self.error, self.scale) = (Some(first.id.clone()), None, None);
        let sources: BTreeSet<String> = items.iter().filter_map(|i| i.source.clone()).collect();
        let work = cx.background_spawn(async move {
            let failed = items.iter().filter_map(|item| {
                let error = catalog.act(&item.id, action).err()?;
                Some(format!("{}: {}", item.name, text::live_error(&error)))
            });
            failed.collect::<Vec<_>>()
        });
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let failed = work.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.acting = None;
                if !failed.is_empty() {
                    hub.error = Some(failed.join("\n").into());
                }
                cx.notify();
            });
            for wait in AFTER {
                cx.background_executor().timer(wait).await;
                let _ = hub.update(cx, |hub, cx| hub.refresh(sources.iter().cloned().collect(), cx));
            }
        })
        .detach();
        cx.notify();
    }

    pub fn confirm_action(&self, cx: &mut Context<Self>) -> ContentDialog {
        let hub = cx.entity();
        let (title, label, production) = match &self.confirming {
            Some(Request { item, action }) => (
                tr!("%{action} “%{name}”", action = text::action(*action), name = item.name),
                text::action(*action),
                item.production,
            ),
            None => Default::default(),
        };
        let warning = match production {
            true => tr!("This is a production system. Whoever is using it will be disconnected."),
            false => tr!("Whoever is using it will be disconnected."),
        };
        ContentDialog::new("confirm-action")
            .open(self.confirming.is_some())
            .title(title)
            .content(warning)
            .primary_button_text(label)
            .close_button_text(tr!("Cancel"))
            .default_button(ContentDialogButton::Close)
            .on_result(move |result, _, cx| {
                hub.update(cx, |hub, cx| {
                    let request = hub.confirming.take();
                    if let Some(request) = request.filter(|_| result == ContentDialogResult::Primary) {
                        hub.act(request, cx);
                    }
                    cx.notify();
                })
            })
    }
}

/// A dot and a word.
pub fn state(item: &Item, colors: Colors) -> Option<gpui::Div> {
    let state = item.state.as_ref()?;
    let color = if state.running { gpui_winui::paint::hsla(colors.success) } else { colors.secondary };
    let dot = div().flex_none().size(px(8.0)).rounded_full().bg(color);
    let word = div().text_size(px(12.0)).text_color(color).child(text::state(&state.text));
    Some(div().flex_none().flex().items_center().gap(px(6.0)).child(dot).child(word))
}
