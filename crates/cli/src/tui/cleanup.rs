//! The entries of the vault that the user may want to delete.

use std::collections::HashSet;

use ratatui::{crossterm::event::KeyEvent, layout::Rect, style::Stylize};
use shellgate_core::{Stale, Why};

use super::{
    App, ago,
    ui::{ACCENT, CARD, Command, Cursor, DIM, FAINT, SELECTED, TEXT, Ui, act, movement, wrap},
};

const SEARCHING: &str = "Testing the entries";

#[derive(Default)]
pub struct Cleanup {
    /// `None` until the first search ends.
    found: Option<Vec<Stale>>,
    chosen: HashSet<String>,
    cursor: Cursor,
}

impl App {
    pub fn search_stale(&mut self) {
        let Some(catalog) = self.catalog.clone().filter(|_| !self.is_working(SEARCHING)) else { return };
        let work = move || (catalog.listen().err().map(|e| e.to_string()), catalog.stale());
        self.work(SEARCHING, work, |app, (error, found)| {
            if let Some(error) = error {
                app.fail(error);
            }
            app.cleanup.chosen.retain(|id| found.iter().any(|s| s.item.id == *id));
            app.cleanup.found = Some(found);
        });
    }

    fn mark_stale(&mut self, index: usize) {
        self.cleanup.cursor.at = index;
        let Some(stale) = self.cleanup.found.iter().flatten().nth(index) else { return };
        let (id, is_editable) = (stale.item.id.clone(), stale.item.editable);
        if !is_editable {
            self.fail("this entry is read-only: add its vault in the settings to delete it");
        } else if !self.cleanup.chosen.remove(&id) {
            self.cleanup.chosen.insert(id);
        }
    }

    pub fn cleanup_key(&mut self, key: KeyEvent) -> bool {
        let Some(by) = movement(&key, 15) else { return false };
        let count = self.cleanup.found.as_ref().map_or(0, Vec::len);
        self.cleanup.cursor.step(by, count);
        true
    }

    pub fn cleanup_commands(&self) -> Vec<Command> {
        let mut commands = Vec::new();
        if self.cleanup.found.as_ref().is_some_and(|f| !f.is_empty()) {
            commands.push(Command::new(&["Space", "Enter"], "Mark", |app| app.mark_stale(app.cleanup.cursor.at)));
            commands.push(Command::new(&["a"], "Mark all or none", |app| {
                let found = app.cleanup.found.iter().flatten().filter(|s| s.item.editable);
                let all: HashSet<String> = found.map(|s| s.item.id.clone()).collect();
                app.cleanup.chosen = if app.cleanup.chosen == all { HashSet::new() } else { all };
            }));
        }
        if !self.cleanup.chosen.is_empty() {
            let label = format!("Delete {}", self.cleanup.chosen.len());
            commands.push(Command::new(&["Del"], label, App::ask_clean));
        }
        commands.push(Command::new(&["r"], "Refresh", |app| {
            let sources = app.catalog.iter().flat_map(|c| c.sources()).map(|(id, _)| id).collect();
            app.refresh(sources);
            app.search_stale();
        }));
        commands
    }

    fn ask_clean(&mut self) {
        let found = self.cleanup.found.iter().flatten().filter(|s| self.cleanup.chosen.contains(&s.item.id));
        let names: Vec<String> = found.map(|s| s.item.name.clone()).collect();
        let ids: Vec<String> = self.cleanup.chosen.iter().cloned().collect();
        let text = format!(
            "They disappear from every device that uses the vault. The remote systems do not change.\n\n{}",
            names.join("\n")
        );
        self.ask(format!("Delete {} entries?", ids.len()), &text, "Delete", move |app| {
            let gone = ids.clone();
            app.change(
                "Deleting",
                move |c| c.delete_all(&gone).map(|()| gone),
                |app, gone| {
                    app.cleanup.chosen.clear();
                    if let Some(found) = &mut app.cleanup.found {
                        found.retain(|s| !gone.contains(&s.item.id));
                    }
                    app.say("Deleted");
                },
            );
        });
    }

    pub fn draw_cleanup(&self, ui: &mut Ui, area: Rect) {
        ui.put(Rect { height: 1, ..area }, "Clean up the vault".fg(TEXT).bold());
        let about = "Entries that probably lead nowhere, as of the last refresh. They are deleted only from the vault: \
                     the remote systems do not change.";
        let mut y = area.y + 1;
        for line in wrap(about, area.width.into()) {
            ui.put(Rect { y, height: 1, ..area }, line.fg(DIM));
            y += 1;
        }
        let list = Rect { y: y + 1, height: (area.bottom()).saturating_sub(y + 1), ..area };
        let Some(found) = &self.cleanup.found else {
            return ui.put(Rect { height: 1, ..list }, "Testing which ones answer…".fg(FAINT));
        };
        if found.is_empty() {
            return ui.put(Rect { height: 1, ..list }, "Nothing to delete.".fg(TEXT));
        }
        ui.wheel(list, |app, by| {
            let count = app.cleanup.found.as_ref().map_or(0, Vec::len);
            app.cleanup.cursor.step(by, count);
        });
        let window = self.cleanup.cursor.window(list.height, found.len());
        for (i, y) in window.clone().zip(list.y..) {
            let Stale { item, why } = &found[i];
            let place = Rect { y, height: 1, width: list.width.saturating_sub(1), ..list };
            let mark = match (item.editable, self.cleanup.chosen.contains(&item.id)) {
                (false, _) => " –  ".fg(FAINT),
                (true, true) => " ✓  ".fg(ACCENT),
                (true, false) => " ○  ".fg(DIM),
            };
            let why = match why {
                Why::Gone => "no longer exists".into(),
                Why::Duplicate(name) => format!("same as “{name}”"),
                Why::Silent(since) => format!("no answer since the first check, {}", ago(*since)),
            };
            ui.put(place, vec![mark, item.name.clone().fg(TEXT), format!("  {}  ", item.group).fg(FAINT), why.fg(DIM)]);
            if i == self.cleanup.cursor.at {
                ui.fill(place, SELECTED);
            } else if ui.is_over(place) {
                ui.fill(place, CARD);
            }
            ui.hit(place, act(move |app| app.mark_stale(i)));
        }
        ui.scrollbar(list, window.start, found.len());
    }
}
