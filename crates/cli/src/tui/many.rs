//! One command on several systems.

use std::{cell::Cell, collections::BTreeSet};

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Margin, Rect},
    style::Stylize,
};
use ratatui_textarea::TextArea;
use shellgate_core::{AskError, Item, Reply, ask_all};

use super::{
    App, Message,
    dialog::Row,
    ui::{ACCENT, BAD, Command, DIM, FAINT, Flow, GOOD, LAYER, TEXT, Ui, act, movement, scroll, text_area},
};

pub struct Many {
    chosen: BTreeSet<String>,
    line: TextArea<'static>,
    typing: bool,
    answers: Vec<Answer>,
    /// Changes at every run, so that late answers of the previous one are ignored.
    run: usize,
    scroll: Cell<usize>,
}

struct Answer {
    item: Item,
    reply: Option<Result<Reply, String>>,
}

impl Default for Many {
    fn default() -> Self {
        Self {
            chosen: BTreeSet::new(),
            line: text_area("", "A line of shell, such as uptime"),
            typing: false,
            answers: Vec::new(),
            run: 0,
            scroll: Cell::new(0),
        }
    }
}

impl Many {
    pub fn has(&self, id: &str) -> bool {
        self.chosen.contains(id)
    }

    pub fn is_running(&self) -> bool {
        self.answers.iter().any(|a| a.reply.is_none())
    }

    pub fn input(&mut self) -> Option<&mut TextArea<'static>> {
        self.typing.then_some(&mut self.line)
    }

    pub fn receive(&mut self, run: usize, index: usize, reply: Result<Reply, AskError>) {
        if run == self.run {
            self.answers[index].reply = Some(reply.map_err(|e| super::sentence(&e.to_string())));
        }
    }

    fn toggle(&mut self, id: &str) {
        if !self.chosen.remove(id) {
            self.chosen.insert(id.into());
        }
    }
}

impl App {
    pub fn mark(&mut self, item: &Item) {
        self.many.toggle(&item.id);
        let count = self.many.chosen.len();
        self.say(format!("Marked: {count}. Run a command on them from page 3"));
    }

    fn chosen_items(&self) -> Vec<Item> {
        self.items.iter().filter(|i| self.many.has(&i.id)).cloned().collect()
    }

    pub fn many_key(&mut self, key: KeyEvent) -> bool {
        if let Some(by) = movement(&key, 15).filter(|_| !matches!(key.code, KeyCode::Home | KeyCode::End)) {
            scroll(&self.many.scroll, by);
            return true;
        }
        if self.many.typing {
            match key.code {
                KeyCode::Esc | KeyCode::Tab => self.many.typing = false,
                KeyCode::Enter => self.ask_many(),
                _ => drop(self.many.line.input(key)),
            }
            return true;
        }
        false
    }

    pub fn many_commands(&self) -> Vec<Command> {
        let mut commands = vec![
            Command::new(&["Enter", "/"], "Write the command", |app| app.many.typing = true),
            Command::new(&["a"], "Choose systems", App::choose_systems),
        ];
        if !self.many.chosen.is_empty() {
            commands.push(Command::new(&["x"], "Run", App::ask_many));
            commands.push(Command::new(&["Del"], "Choose none", |app| app.many.chosen.clear()));
        }
        commands
    }

    fn choose_systems(&mut self) {
        self.search_menu("Systems", |app| {
            let usable = app.items.iter().filter(|i| i.blocked.is_none());
            let row = |item: &Item| {
                let id = item.id.clone();
                let mut group = item.group.clone();
                if item.production {
                    group.push_str("  production");
                }
                let row = Row::new(&item.name, group, move |app| app.many.toggle(&id)).stays();
                if app.many.has(&item.id) { row.marked("✓", ACCENT) } else { row.marked("○", FAINT) }
            };
            usable.map(row).collect()
        });
    }

    /// Asks before touching a production system.
    fn ask_many(&mut self) {
        let items = self.chosen_items();
        if items.is_empty() {
            return self.choose_systems();
        }
        if self.many.line.lines()[0].trim().is_empty() {
            self.many.typing = true;
            return;
        }
        if self.many.is_running() {
            return self.fail("wait for the systems that have not answered yet");
        }
        let production: Vec<&str> = items.iter().filter(|i| i.production).map(|i| i.name.as_str()).collect();
        if production.is_empty() {
            return self.run_many();
        }
        let text = format!("{}\n\nProduction systems: {}", self.many.line.lines()[0], production.join(", "));
        self.ask(format!("Run on {} systems?", items.len()), &text, "Run", App::run_many);
    }

    fn run_many(&mut self) {
        let (Some(catalog), items) = (self.catalog.clone(), self.chosen_items()) else { return };
        let (ids, line) = (items.iter().map(|i| i.id.clone()).collect::<Vec<_>>(), self.many.line.lines()[0].clone());
        self.count += 1;
        let (run, sender) = (self.count, self.sender.clone());
        (self.many.run, self.many.typing) = (run, false);
        self.many.answers = items.into_iter().map(|item| Answer { item, reply: None }).collect();
        self.many.scroll.set(0);
        let work = move || {
            ask_all(&catalog, &ids, &line, |index, reply| {
                // Nobody listens after the program ends.
                let _ = sender.send(Message::Reply { run, index, reply });
            });
        };
        self.work("Running on several systems", work, |_, ()| {});
    }

    pub fn draw_many(&self, ui: &mut Ui, area: Rect) {
        let many = &self.many;
        ui.put(Rect { height: 1, ..area }, "Run one command on several systems".fg(TEXT).bold());
        let chosen = self.chosen_items();
        let names: Vec<&str> = chosen.iter().map(|i| i.name.as_str()).collect();
        let list = match names.is_empty() {
            true => "none: mark them with Space in the connections, or press a".to_string(),
            false => names.join(", "),
        };
        let choose = Command::new(&["a"], "Choose", App::choose_systems);
        let width = ui.button(area.x, area.y + 2, &choose, false);
        let text =
            Rect { x: area.x + width + 1, y: area.y + 2, height: 1, width: area.width.saturating_sub(width + 1) };
        ui.put(text, vec![format!("{} systems: ", chosen.len()).fg(DIM), list.fg(TEXT)]);
        let run = Command { keys: Vec::new(), label: "Run".into(), run: act(App::ask_many) };
        let width = super::ui::button_width(&run);
        let line = Rect { y: area.y + 4, height: 1, width: area.width.saturating_sub(width + 1), ..area };
        ui.input(line, &many.line, many.typing);
        ui.hit(line, act(|app| app.many.typing = true));
        ui.button(line.right() + 1, line.y, &run, true);
        let body = Rect { y: area.y + 6, height: area.height.saturating_sub(6), ..area };
        if many.answers.is_empty() {
            return;
        }
        ui.fill(body, LAYER);
        ui.wheel(body, |app, by| scroll(&app.many.scroll, by));
        let mut flow = Flow::new(body.inner(Margin::new(1, 0)), &many.scroll);
        for answer in &many.answers {
            let (mark, end) = match &answer.reply {
                None => (ui.spinner().fg(ACCENT), "".fg(DIM)),
                Some(Ok(Reply { code: Some(0), .. })) => ("✓".fg(GOOD), "".fg(DIM)),
                Some(Ok(Reply { code: Some(code), .. })) => ("✗".fg(BAD), format!("  code {code}").fg(BAD)),
                Some(Ok(Reply { code: None, .. })) => ("✗".fg(BAD), "  stopped".fg(BAD)),
                Some(Err(_)) => ("✗".fg(BAD), "  failed".fg(BAD)),
            };
            flow.line(ui, vec![mark, format!(" {}", answer.item.name).fg(TEXT).bold(), end]);
            match &answer.reply {
                Some(Ok(reply)) => flow.text(ui, reply.text.trim_end(), DIM),
                Some(Err(error)) => flow.text(ui, error, DIM),
                None => {}
            }
            flow.line(ui, "");
        }
        flow.end(ui, &many.scroll);
    }
}
