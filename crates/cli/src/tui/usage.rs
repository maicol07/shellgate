//! How busy a system is, live, as long as its window is open.

use std::{
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    thread,
};

use shellgate_core::{Amount, Item, LiveError, Metrics};

use super::{
    App,
    dialog::Row,
    files::size,
    ui::{BAD, wrap},
};

const BAR: usize = 24;

pub struct Usage {
    receiver: Receiver<Result<Metrics, LiveError>>,
    last: Option<Metrics>,
    error: Option<String>,
    /// Dropping it closes the connection.
    _open: Arc<()>,
}

impl App {
    /// The user has asked for it: it may need an approval of AWS, Kubernetes or Docker.
    pub fn show_usage(&mut self, item: &Item) {
        let Some(catalog) = self.catalog.clone() else { return };
        let (sender, receiver) = channel();
        let open = Arc::new(());
        let (id, watched) = (item.id.clone(), Arc::downgrade(&open));
        thread::spawn(move || {
            let started = catalog.meter(&id).map_err(LiveError::from).and_then(|m| m.start(catalog));
            let mut monitor = match started {
                Ok(monitor) => monitor,
                // Nobody listens if the window is closed.
                Err(error) => return drop(sender.send(Err(error))),
            };
            while watched.strong_count() > 0 {
                if let Some(sample) = monitor.read().transpose() {
                    let is_last = sample.is_err();
                    if sender.send(sample).is_err() || is_last {
                        return;
                    }
                }
                thread::sleep(monitor.pause());
            }
        });
        self.usage = Some(Usage { receiver, last: None, error: None, _open: open });
        self.menu(item.name.clone(), |app| app.usage.as_ref().map(Usage::rows).unwrap_or_default());
    }

    pub fn read_usage(&mut self) {
        if self.dialogs.is_empty() {
            self.usage = None;
        }
        let Some(usage) = &mut self.usage else { return };
        while let Ok(sample) = usage.receiver.try_recv() {
            match sample {
                Ok(sample) => usage.last = Some(sample),
                // Old numbers would look like the present ones.
                Err(error) => (usage.last, usage.error) = (None, Some(super::sentence(&error.to_string()))),
            }
        }
    }
}

impl Usage {
    fn rows(&self) -> Vec<Row> {
        match (&self.error, &self.last) {
            (Some(error), _) => wrap(error, 90).into_iter().map(|l| Row::note(l, "").marked("✗", BAD)).collect(),
            (None, None) => vec![Row::note("Measuring…", "")],
            (None, Some(metrics)) => rows(metrics),
        }
    }
}

fn rows(metrics: &Metrics) -> Vec<Row> {
    // Only a host has a load: the percentage of the others is of one core, and can pass 100.
    let cpu = match (&metrics.load, metrics.cpu) {
        (Some(_), cpu) => Some(("CPU", cpu.map_or("…".into(), |c| format!("{} {c:.0}%", bar(c))))),
        (None, cpu) => cpu.map(|c| ("CPU, of one core", format!("{c:.1}%"))),
    };
    let text = |label, text: &Option<String>| text.clone().map(|t| (label, t));
    let all = [
        cpu,
        metrics.memory.map(|m| ("Memory", amount(m))),
        metrics.disk.map(|d| ("Disk", amount(d))),
        text("Load", &metrics.load),
        metrics.uptime.map(|u| ("Running for", duration(u))),
        text("Network, in and out", &metrics.network),
        text("Disk, read and written", &metrics.blocks),
    ];
    all.into_iter().flatten().map(|(label, value)| Row::note(label, value)).collect()
}

fn bar(percent: f64) -> String {
    let full = ((percent / 100.0 * BAR as f64).round() as usize).min(BAR);
    format!("{}{}", "█".repeat(full), "░".repeat(BAR - full))
}

fn amount(Amount { used, total }: Amount) -> String {
    match total.filter(|t| *t > 0) {
        Some(total) => {
            let percent = 100.0 * used as f64 / total as f64;
            format!("{} {percent:.0}%  {} / {}", bar(percent), size(used), size(total))
        }
        None => size(used),
    }
}

fn duration(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    if days > 0 { format!("{days} d {hours} h") } else { format!("{hours} h {minutes} min") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_only_what_is_known() {
        let memory = Some(Amount { used: 1024, total: Some(2048) });
        let host =
            Metrics { cpu: Some(250.0), memory, load: Some("1".into()), uptime: Some(90_000), ..Default::default() };
        let shown: Vec<_> = rows(&host).into_iter().map(|r| (r.text, r.detail)).collect();
        assert_eq!(shown.len(), 4);
        assert_eq!(shown[0].1, format!("{} 250%", "█".repeat(BAR)));
        assert!(shown[1].1.contains(" 50%"), "{shown:?}");
        assert_eq!(shown[3].1, "1 d 1 h");
        let container = Metrics { cpu: Some(150.0), ..Default::default() };
        assert_eq!(rows(&container)[0].detail, "150.0%");
    }
}
