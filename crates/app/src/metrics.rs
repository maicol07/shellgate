//! How busy the system of a tab is, live.

use std::time::Duration;

use gpui::{
    AsyncApp, Context, Div, IntoElement, ParentElement, SharedString, Styled, Task, WeakEntity, div, prelude::*, px,
};
use gpui_winui::{Button, ProgressBar, ProgressRing, icons::glyphs};
use shellgate_core::{Amount, Item, LiveError, Metrics};

use crate::{
    hub::{Colors, Hub, field},
    tabs::{Part, Tab, button},
    text,
};

/// How long to keep the connection after leaving the overview: a new one is slow, and may ask for an approval.
const KEPT: Duration = Duration::from_secs(60);

pub struct MetricsView {
    last: Option<Metrics>,
    error: Option<SharedString>,
    _reader: Task<()>,
    /// Dropping it closes the connection.
    _monitor: Task<()>,
    /// Ends the rest, when nobody looks.
    leaving: Option<Task<()>>,
}

impl Hub {
    fn tab_of(&mut self, id: &str) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// Starts to measure the system of a tab, if the user asked for it or its connection asks for no approval.
    pub fn measure_if_wanted(&mut self, id: &str, cx: &mut Context<Self>) {
        let automatic = self.settings.auto_metrics
            && self.catalog.as_ref().and_then(|c| c.meter(id).ok()).is_some_and(|m| !m.is_on_request());
        if self
            .tab_of(id)
            .is_some_and(|t| t.metrics.as_ref().is_none_or(|m| m.error.is_some()) && (t.measured || automatic))
        {
            self.measure(id, cx);
        }
    }

    /// Closes, after a while, the connections of the overviews that are no longer shown.
    pub fn leave_metrics(&mut self, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            let Some(view) = &mut tab.metrics else { continue };
            if self.tab.as_ref() == Some(&tab.id) && tab.part == Part::Overview {
                view.leaving = None;
            } else if view.leaving.is_none() {
                let id = tab.id.clone();
                view.leaving = Some(cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
                    cx.background_executor().timer(KEPT).await;
                    let _ = hub.update(cx, |hub, _| {
                        if let Some(tab) = hub.tab_of(&id) {
                            tab.metrics = None;
                        }
                    });
                }));
            }
        }
    }

    fn measure(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(catalog) = self.catalog.clone() else { return };
        let (sender, receiver) = async_channel::unbounded::<Result<Metrics, LiveError>>();
        let executor = cx.background_executor().clone();
        let measured = id.to_string();
        let monitor = cx.background_spawn(async move {
            let started = catalog.meter(&measured).map_err(LiveError::from).and_then(|m| m.start(catalog));
            let mut monitor = match started {
                Ok(monitor) => monitor,
                Err(error) => {
                    let _ = sender.send(Err(error)).await;
                    return;
                }
            };
            loop {
                if let Some(sample) = monitor.read().transpose() {
                    let is_last = sample.is_err();
                    if sender.send(sample).await.is_err() || is_last {
                        return;
                    }
                }
                executor.timer(monitor.pause()).await;
            }
        });
        let shown = id.to_string();
        let reader = cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Ok(sample) = receiver.recv().await {
                let updated = hub.update(cx, |hub, cx| {
                    if let Some(view) = hub.tab_of(&shown).and_then(|t| t.metrics.as_mut()) {
                        match sample {
                            Ok(sample) => view.last = Some(sample),
                            // Old numbers would look like the present ones.
                            Err(error) => (view.last, view.error) = (None, Some(text::live_error(&error))),
                        }
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
        });
        if let Some(tab) = self.tab_of(id) {
            tab.metrics =
                Some(MetricsView { last: None, error: None, _reader: reader, _monitor: monitor, leaving: None });
        }
        cx.notify();
    }

    /// `None` if the system cannot be measured.
    pub fn metrics_section(&self, item: &Item, colors: Colors, cx: &mut Context<Self>) -> Option<Div> {
        let id = item.id.clone();
        let start = cx.listener(move |hub, _, _, cx| {
            if let Some(tab) = hub.tab_of(&id) {
                tab.measured = true;
            }
            hub.measure(&id, cx);
        });
        let Some(view) = self.tabs.iter().find(|t| t.id == item.id).and_then(|t| t.metrics.as_ref()) else {
            self.catalog.as_ref()?.meter(&item.id).ok()?;
            let show = button("show-metrics", glyphs::HEALTH, tr!("Show the metrics")).on_click(start);
            return Some(div().flex().child(show));
        };
        Some(match (&view.error, &view.last) {
            (Some(error), _) => div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(div().flex_1().min_w(px(0.0)).text_color(colors.secondary).child(error.clone()))
                .child(Button::new("retry-metrics").content(tr!("Try again")).on_click(start)),
            (None, None) => div().child(ProgressRing::new("measuring").size(px(16.0))),
            (None, Some(metrics)) => gauges(metrics, colors),
        })
    }
}

fn gauges(metrics: &Metrics, colors: Colors) -> Div {
    // Only a host has a load: the percentage of the others is of one core, and can pass 100.
    let cpu = if metrics.load.is_some() {
        let value = metrics.cpu.map_or("…".into(), |c| format!("{c:.0}%"));
        Some(gauge("cpu", "CPU".into(), value, Some(metrics.cpu.unwrap_or_default()), colors))
    } else {
        metrics.cpu.map(|c| gauge("cpu", tr!("CPU, of one core"), format!("{c:.1}%"), None, colors))
    };
    let amount = |id, label, amount: Option<Amount>| amount.map(|a| gauge(id, label, size(a), percent(a), colors));
    let bars = [cpu, amount("memory", tr!("Memory"), metrics.memory), amount("disk", tr!("Disk"), metrics.disk)];
    let uptime = metrics.uptime.map(duration).unwrap_or_default();
    let facts = [
        field(tr!("Load"), metrics.load.as_deref().unwrap_or_default(), colors),
        field(tr!("Running for"), &uptime, colors),
        field(tr!("Network, in and out"), metrics.network.as_deref().unwrap_or_default(), colors),
        field(tr!("Disk, read and written"), metrics.blocks.as_deref().unwrap_or_default(), colors),
    ];
    let row = || div().w_full().flex().flex_wrap().gap(px(24.0));
    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(row().children(bars.into_iter().flatten()))
        .child(row().children(facts.into_iter().flatten()))
}

fn gauge(
    id: &'static str,
    label: SharedString,
    value: String,
    percent: Option<f64>,
    colors: Colors,
) -> impl IntoElement {
    let bar = percent.map(|p| ProgressBar::new(id).range(0.0, 100.0).value(p).accessibility_label(label.clone()));
    let title = div()
        .flex()
        .justify_between()
        .gap(px(8.0))
        .child(div().text_size(px(12.0)).text_color(colors.secondary).child(label))
        .child(value);
    div().flex_1().min_w(px(180.0)).flex().flex_col().gap(px(6.0)).child(title).children(bar)
}

fn percent(amount: Amount) -> Option<f64> {
    amount.total.filter(|t| *t > 0).map(|total| 100.0 * amount.used as f64 / total as f64)
}

fn size(amount: Amount) -> String {
    let size = |n| humansize::format_size(n, humansize::WINDOWS.decimal_places(1));
    match (amount.total, percent(amount)) {
        (Some(total), Some(percent)) => format!("{} / {} ({percent:.0}%)", size(amount.used), size(total)),
        _ => size(amount.used),
    }
}

fn duration(seconds: u64) -> SharedString {
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    match days {
        0 => tr!("%{hours} h %{minutes} min", hours = hours, minutes = minutes),
        _ => tr!("%{days} d %{hours} h", days = days, hours = hours),
    }
}
