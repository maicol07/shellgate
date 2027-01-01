//! The copies between two systems, also with other programs.

use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::Duration,
};

use gpui::{AppContext, AsyncApp, ClipboardEntry, Context, Task, WeakEntity};
use shellgate_core::{Expected, FileEntry, FileKind, Files, FilesError, Progress, copy_dir, copy_file, pick};

use super::{Ask, Job, Picked, Transfer};
use crate::{
    hub::Hub,
    platform::{
        exchange::{self, Offer, Staged},
        staging,
    },
    text,
};

/// How often progress is shown.
const TICK: Duration = Duration::from_millis(200);

impl Hub {
    pub(super) fn picked(&self, side: usize, rows: &[usize]) -> Option<Picked> {
        let pane = &self.browser.panes[side];
        let entries: Vec<_> =
            rows.iter().filter_map(|row| pane.entries.get(*row)).map(|e| (pane.path.clone(), e.clone())).collect();
        // The drives of this PC are not files.
        let usable = !entries.is_empty() && !pane.path.is_empty();
        pane.files.clone().filter(|_| usable).map(|from| Picked { from, entries })
    }

    /// Copies into the directory of a pane, or into the directory `name` in it.
    pub(super) fn receive(&mut self, mut picked: Picked, side: usize, name: Option<&str>, cx: &mut Context<Self>) {
        let pane = &self.browser.panes[side];
        let Some(to) = pane.files.clone().filter(|_| !pane.path.is_empty()) else { return };
        let into = name.map_or(pane.path.clone(), |name| to.join(&pane.path, name));
        if Arc::ptr_eq(&picked.from, &to) || (picked.from.is_local() && to.is_local()) {
            // Where it already is, or into itself: the mouse has only slipped.
            picked.entries.retain(|(dir, e)| *dir != into && picked.from.join(dir, &e.name) != into);
        }
        if picked.entries.is_empty() {
            return;
        }
        let job = Job { picked, to, into, system: pane.name.clone(), id: pane.id.clone(), replace: false };
        if self.is_production(job.id.as_deref()) {
            self.browser.ask = Some(Ask::Copy(job));
            return cx.notify();
        }
        self.transfer(job, cx).detach();
    }

    /// Files of this PC, from another program.
    fn receive_paths(&mut self, paths: &[PathBuf], side: usize, name: Option<&str>, cx: &mut Context<Self>) {
        self.receive(Picked { from: Arc::new(Files::local()), entries: pick(paths) }, side, name, cx);
    }

    pub(super) fn dropped(&mut self, paths: &[PathBuf], side: usize, name: Option<&str>, cx: &mut Context<Self>) {
        match self.browser.dragged.take() {
            Some(picked) => self.receive(picked, side, name, cx),
            None => self.receive_paths(paths, side, name, cx),
        }
    }

    pub(super) fn paste(&mut self, side: usize, cx: &mut Context<Self>) {
        let number = exchange::clipboard_number();
        if let Some((picked, _)) = self.browser.copied.clone().filter(|(_, n)| *n == number) {
            return self.receive(picked, side, None, cx);
        }
        let entries = cx.read_from_clipboard().map(|item| item.into_entries()).into_iter().flatten();
        let paths =
            entries.filter_map(|e| if let ClipboardEntry::ExternalPaths(paths) = e { Some(paths) } else { None });
        match paths.last() {
            Some(paths) => self.receive_paths(paths.paths(), side, None, cx),
            None => {
                self.browser.panes[side].error = Some(tr!("There are no files on the clipboard."));
                cx.notify();
            }
        }
    }

    pub(super) fn copy_out(&mut self, side: usize, cx: &mut Context<Self>) {
        let Some(picked) = self.picked(side, &self.browser.panes[side].selected) else { return };
        let offer = self.offer(&picked, cx);
        // Windows calls the window back: nothing can be borrowed here.
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            #[cfg(windows)]
            let result = exchange::copy(offer);
            #[cfg(not(windows))]
            let result = match offer {
                Offer::Paths(paths) => exchange::copy(&paths),
                Offer::Remote(..) => match Self::stage(&hub, picked.clone(), cx).await {
                    Some(staged) => exchange::copy_staged(staged),
                    // The row of the transfer says why.
                    None => return,
                },
            };
            let _ = hub.update(cx, |hub, cx| {
                match result {
                    Ok(number) => hub.browser.copied = Some((picked, number)),
                    Err(error) => hub.browser.panes[side].error = Some(error.message().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What other programs can take of a drag that begins.
    pub(super) fn drag(&mut self, side: usize, rows: &[usize], cx: &mut Context<Self>) -> Option<Offer> {
        let picked = self.picked(side, rows)?;
        let offer = self.offer(&picked, cx);
        self.browser.dragged = Some(picked);
        Some(offer)
    }

    /// What another program receives. It asks for the files from a thread of its own.
    fn offer(&self, picked: &Picked, cx: &mut Context<Self>) -> Offer {
        if picked.from.is_local() {
            return Offer::Paths(picked.entries.iter().map(|(dir, e)| PathBuf::from(dir).join(&e.name)).collect());
        }
        let names = picked.entries.iter().map(|(_, e)| (e.name.clone(), e.kind == FileKind::Dir)).collect();
        let (ask, asked) = async_channel::unbounded::<mpsc::Sender<Staged>>();
        let picked = picked.clone();
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Ok(answer) = asked.recv().await {
                // Without an answer the program knows that there is nothing.
                if let Some(staged) = Self::stage(&hub, picked.clone(), cx).await {
                    let _ = answer.send(staged);
                }
            }
        })
        .detach();
        Offer::Remote(
            names,
            Box::new(move || {
                let (answer, answered) = mpsc::channel();
                ask.send_blocking(answer).ok()?;
                answered.recv().ok()
            }),
        )
    }

    /// Copies the files into a temporary directory of this PC.
    async fn stage(hub: &WeakEntity<Self>, picked: Picked, cx: &mut AsyncApp) -> Option<Staged> {
        let dir = staging::staging_dir();
        let copied = hub.update(cx, |hub, cx| {
            let dir = dir.map_err(|source| FilesError::Local { path: String::new(), source })?;
            let (to, into) = (Arc::new(Files::local()), dir.path().to_string_lossy().into_owned());
            let job = Job { picked, to, into, system: tr!("another program"), id: None, replace: false };
            Ok((dir, hub.transfer(job, cx)))
        });
        let staged = match copied.ok()? {
            // The row of the transfer says why.
            Ok((dir, all)) => all.await.then(|| Staged::new(dir))?,
            Err(error) => Err(error),
        };
        let failed = |error: FilesError| {
            let _ = hub.update(cx, |hub, cx| {
                hub.browser.count += 1;
                let (id, outcome) = (hub.browser.count, Some(text::files_error(&error)));
                let label = tr!("Copy to %{system}", system = tr!("another program"));
                hub.browser.transfers.push(Transfer { id, label, progress: Arc::default(), outcome });
                cx.notify();
            });
        };
        staged.map_err(failed).ok()
    }

    /// Copies one thing at a time. The files that already exist wait for an answer.
    /// Gives whether everything was copied.
    pub(super) fn transfer(&mut self, job: Job, cx: &mut Context<Self>) -> Task<bool> {
        let steps: Vec<_> = job
            .picked
            .entries
            .iter()
            .map(|(dir, entry)| {
                let label = tr!("%{name} to %{system}", name = entry.name, system = job.system);
                let progress = Arc::new(Progress::default());
                self.browser.count += 1;
                let id = self.browser.count;
                self.browser.transfers.push(Transfer { id, label, progress: progress.clone(), outcome: None });
                (id, dir.clone(), entry.clone(), progress)
            })
            .collect();
        let copying = cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            let (mut existing, mut all) = (Vec::new(), true);
            for (id, dir, entry, progress) in steps {
                let (job, from, copied) = (job.clone(), dir.clone(), entry.clone());
                let result = cx.background_spawn(async move { copy_entry(&job, &from, &copied, &progress) }).await;
                all &= result.is_ok();
                let _ = hub.update(cx, |hub, cx| {
                    let transfers = &mut hub.browser.transfers;
                    let outcome = match result {
                        Ok(skipped) if skipped.is_empty() => None,
                        Ok(skipped) => Some(tr!("Left out: %{names}", names = skipped.join(", "))),
                        Err(FilesError::Cancelled) => None,
                        Err(FilesError::Exists) if entry.kind == FileKind::File => {
                            existing.push((dir, entry));
                            None
                        }
                        Err(error) => Some(text::files_error(&error)),
                    };
                    match outcome {
                        None => transfers.retain(|t| t.id != id),
                        some => transfers.iter_mut().filter(|t| t.id == id).for_each(|t| t.outcome = some.clone()),
                    }
                    cx.notify();
                });
            }
            let _ = hub.update(cx, |hub, cx| {
                for side in 0..2 {
                    let pane = &hub.browser.panes[side];
                    if pane.path == job.into && pane.files.as_ref().is_some_and(|f| Arc::ptr_eq(f, &job.to)) {
                        hub.reload_pane(side, cx);
                    }
                }
                if !existing.is_empty() {
                    hub.browser.ask = Some(Ask::Copy(Job {
                        picked: Picked { entries: existing, ..job.picked },
                        replace: true,
                        ..job
                    }));
                }
                cx.notify();
            });
            all
        });
        self.tick(cx);
        cx.notify();
        copying
    }

    /// Shows the progress as long as something is moving.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.browser.ticking, true) {
            return;
        }
        cx.spawn(async move |hub: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(TICK).await;
                let going = hub.update(cx, |hub, cx| {
                    cx.notify();
                    hub.browser.ticking = hub.browser.transfers.iter().any(|t| t.outcome.is_none());
                    hub.browser.ticking
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }
}

fn copy_entry(job: &Job, dir: &str, entry: &FileEntry, progress: &Progress) -> Result<Vec<String>, FilesError> {
    let from = &job.picked.from;
    match entry.kind {
        FileKind::Dir => copy_dir(from, dir, &entry.name, &job.to, &job.into, progress),
        FileKind::File => {
            let (path, to) = (from.join(dir, &entry.name), job.to.place(&job.into, &entry.name)?);
            let expected = if job.replace { Expected::Anything } else { Expected::Nothing };
            copy_file(from, &path, &job.to, &to, &expected, progress).map(|_| Vec::new())
        }
        FileKind::Special => Err(FilesError::Unsupported("copying a special file")),
    }
}
