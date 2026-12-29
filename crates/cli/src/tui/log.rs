//! The live log of a connection.

use std::{collections::VecDeque, sync::Arc};

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    style::{Color, Stylize},
};
use ratatui_textarea::TextArea;
use shellgate_core::{Catalog, Item, LOG_LINES, LiveError, Log};

use super::{
    App, Page,
    dialog::Field,
    ui::{ACCENT, BAD, Command, DIM, FAINT, GOOD, TEXT, Ui, WARN, act, movement, text_area, wrap},
};

pub struct LogView {
    item: Item,
    unit: Option<String>,
    log: Log,
    lines: VecDeque<Arc<str>>,
    seen: usize,
    is_open: bool,
    filter: TextArea<'static>,
    filtering: bool,
    /// Lines between the last one and the bottom of the screen. Zero follows the log.
    back: usize,
}

impl LogView {
    pub fn open(catalog: &Catalog, item: &Item, unit: Option<String>) -> Result<Self, LiveError> {
        Ok(Self {
            log: Log::follow(catalog, &item.id, unit.as_deref())?,
            item: item.clone(),
            unit,
            lines: VecDeque::new(),
            seen: 0,
            is_open: true,
            filter: text_area("", "Show only the lines with…"),
            filtering: false,
            back: 0,
        })
    }

    pub fn input(&mut self) -> Option<&mut TextArea<'static>> {
        self.filtering.then_some(&mut self.filter)
    }

    fn wanted(&self) -> String {
        self.filter.lines()[0].to_lowercase()
    }

    pub fn read(&mut self) {
        // Read before the lines, or the last ones could be lost.
        self.is_open = self.log.is_open();
        let (new, seen) = self.log.after(self.seen);
        self.seen = seen;
        if self.back > 0 {
            // What the user is reading does not move.
            let wanted = self.wanted();
            self.back += new.iter().filter(|l| l.to_lowercase().contains(&wanted)).count();
        }
        self.lines.extend(new);
        self.lines.drain(..self.lines.len().saturating_sub(LOG_LINES));
    }

    fn step(&mut self, by: isize) {
        let wanted = self.wanted();
        let count = self.lines.iter().filter(|l| l.to_lowercase().contains(&wanted)).count();
        self.back = self.back.saturating_add_signed(-by).min(count.saturating_sub(1));
    }
}

fn color(line: &str) -> Color {
    let line = line.to_lowercase();
    match () {
        () if ["error", "fatal", "panic", "critical"].iter().any(|w| line.contains(w)) => BAD,
        () if line.contains("warn") => WARN,
        () => TEXT,
    }
}

impl App {
    pub fn log_key(&mut self, key: KeyEvent) -> bool {
        let Some(log) = &mut self.log else { return false };
        if let Some(by) = movement(&key, 20) {
            log.step(by);
            return true;
        }
        if log.filtering {
            match key.code {
                KeyCode::Esc => (log.filtering, log.filter) = (false, text_area("", "Show only the lines with…")),
                KeyCode::Enter | KeyCode::Tab => log.filtering = false,
                _ => {
                    log.filter.input(key);
                    log.back = 0;
                }
            }
            return true;
        }
        false
    }

    pub fn log_commands(&self) -> Vec<Command> {
        let Some(log) = &self.log else { return Vec::new() };
        let mut commands = vec![
            Command::new(&["Esc"], "Back", |app| (app.page, app.log) = (Page::Connections, None)),
            Command::new(&["/"], "Filter", |app| {
                if let Some(log) = &mut app.log {
                    log.filtering = true;
                }
            }),
            Command::new(&["Space"], if log.back > 0 { "Follow" } else { "Pause" }, |app| {
                if let Some(log) = &mut app.log {
                    log.back = usize::from(log.back == 0);
                }
            }),
        ];
        // Only the journal of a system has units.
        if log.item.source.is_none() || log.item.kind == shellgate_core::Kind::Aws {
            commands.push(Command::new(&["u"], "Unit…", App::ask_unit));
        }
        commands
    }

    fn ask_unit(&mut self) {
        let Some(log) = &self.log else { return };
        let field = Field::text("systemd unit", log.unit.as_deref().unwrap_or_default(), "Empty for all of them");
        self.form("Show one unit", "Show", vec![field], |app, form| {
            let unit = Some(form.fields[0].value().trim().to_string()).filter(|u| !u.is_empty());
            let (Some(catalog), Some(log)) = (&app.catalog, &app.log) else { return };
            match LogView::open(catalog, &log.item, unit) {
                Ok(log) => {
                    app.log = Some(log);
                    app.end_form(form.id, Ok(()));
                }
                Err(error) => app.end_form(form.id, Err(super::sentence(&error.to_string()))),
            }
        });
    }

    pub fn draw_log(&self, ui: &mut Ui, area: Rect) {
        let Some(log) = &self.log else { return };
        let head = Rect { height: 1, ..area };
        let unit = log.unit.as_ref().map(|u| format!("  {u}")).unwrap_or_default();
        let state = match (log.is_open, log.back) {
            (false, _) => "  ended".fg(BAD),
            (true, 0) => "  ● live".fg(GOOD),
            (true, back) => format!("  paused, {back} lines below").fg(ACCENT),
        };
        ui.put(
            Rect { width: area.width / 2, ..head },
            vec!["Log of ".fg(DIM), log.item.name.clone().fg(TEXT).bold(), unit.fg(DIM), state],
        );
        let filter = Rect { x: area.x + area.width / 2 + 1, width: area.width - area.width / 2 - 1, ..head };
        ui.input(filter, &log.filter, log.filtering);
        ui.hit(
            filter,
            act(|app| {
                if let Some(log) = &mut app.log {
                    log.filtering = true;
                }
            }),
        );
        let text = Rect { y: area.y + 2, height: area.height.saturating_sub(2), ..area };
        ui.wheel(text, |app, by| {
            if let Some(log) = &mut app.log {
                log.step(by);
            }
        });
        let wanted = log.wanted();
        let mut found = log.lines.iter().rev().filter(|l| l.to_lowercase().contains(&wanted)).skip(log.back).peekable();
        if found.peek().is_none() {
            let nothing = if log.lines.is_empty() { "Nothing yet." } else { "No line contains this text." };
            ui.put(Rect { height: 1, ..text }, nothing.fg(FAINT));
        }
        // From the bottom, since a line can take more than one row.
        let mut rows = Vec::new();
        while rows.len() < text.height.into() {
            let Some(line) = found.next() else { break };
            let color = color(line);
            let parts = wrap(line, text.width.into());
            rows.extend(parts.into_iter().rev().map(|p| p.fg(color)));
        }
        rows.truncate(text.height.into());
        let top = text.y;
        for (row, y) in rows.into_iter().rev().zip(top..) {
            ui.put(Rect { y, height: 1, ..text }, row);
        }
    }
}
