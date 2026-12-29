//! The list of the connections.

use std::{cell::Cell, collections::HashSet};

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Margin, Rect},
    style::{Style, Stylize},
    text::Span,
};
use ratatui_textarea::TextArea;
use shellgate_core::{Item, Kind};
use unicode_width::UnicodeWidthStr;

use super::{
    App,
    ui::{
        ACCENT, BAD, BASE, CARD, Command, Cursor, DIM, FAINT, GOOD, HOVER, Hit, LAYER, SELECTED, TEXT, Ui, act,
        movement, scroll, text_area,
    },
};

const KINDS: [Kind; 8] =
    [Kind::Server, Kind::Container, Kind::Service, Kind::Kubernetes, Kind::Aws, Kind::Shell, Kind::Local, Kind::Other];
const RECENT: usize = 3;
/// Below this width the details go under the list.
const WIDE: u16 = 100;
/// Below this height there is no room for them.
const TALL: u16 = 26;

/// A line of the list. `None` as the kind is for the recent ones.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Place {
    Group(Option<Kind>, String),
    Item(Option<Kind>, String),
}

struct Line<'a> {
    place: Place,
    /// `None` for the title of a group.
    item: Option<&'a Item>,
    count: usize,
    is_open: bool,
}

fn search_field() -> TextArea<'static> {
    text_area("", "Search by name, host, group or tag")
}

pub struct Home {
    query: TextArea<'static>,
    searching: bool,
    section: Option<Kind>,
    /// Groups whose state differs from the default of their kind.
    toggled: HashSet<(Option<Kind>, String)>,
    chosen: Option<Place>,
    cursor: Cursor,
    /// Of the details.
    pub scroll: Cell<usize>,
    /// A connection to show as soon as the list has it.
    pub wanted: Option<String>,
}

impl Default for Home {
    fn default() -> Self {
        Self {
            query: search_field(),
            searching: false,
            section: None,
            toggled: HashSet::new(),
            chosen: None,
            cursor: Cursor::default(),
            scroll: Cell::new(0),
            wanted: None,
        }
    }
}

impl Home {
    pub fn input(&mut self) -> Option<&mut TextArea<'static>> {
        self.searching.then_some(&mut self.query)
    }

    pub fn loaded(&mut self, items: &[Item]) {
        self.section.take_if(|s| items.iter().all(|i| i.kind != *s));
        if let Some(item) = self.wanted.take().and_then(|id| items.iter().find(|i| i.id == id)) {
            self.show(item);
        } else if self.chosen.is_none() {
            // The first connection, not the title of its group.
            self.cursor.at = 1;
        }
    }

    fn show(&mut self, item: &Item) {
        (self.section, self.query) = (None, search_field());
        let group = (Some(item.kind), item.group.clone());
        if !is_open_by_default(Some(item.kind), 2) {
            self.toggled.insert(group);
        }
        self.chosen = Some(Place::Item(Some(item.kind), item.id.clone()));
    }
}

fn is_open_by_default(kind: Option<Kind>, count: usize) -> bool {
    count == 1 || matches!(kind, None | Some(Kind::Server | Kind::Local))
}

pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Server => "SSH servers",
        Kind::Container => "Containers",
        Kind::Service => "Stacks and services",
        Kind::Kubernetes => "Kubernetes",
        Kind::Aws => "AWS",
        Kind::Local => "This PC",
        Kind::Shell => "Shell environments",
        Kind::Other => "Other",
    }
}

/// The dot that says whether it is running, if that is known.
pub fn dot(item: &Item) -> Span<'static> {
    match &item.state {
        Some(state) if state.running => "●".fg(GOOD),
        Some(_) => "○".fg(FAINT),
        None if item.blocked.is_some() => "×".fg(FAINT),
        None => "·".fg(DIM),
    }
}

impl App {
    fn lines<'a>(&'a self) -> Vec<Line<'a>> {
        let query = self.home.query.lines()[0].trim().to_lowercase();
        let found: Vec<&Item> = self
            .items
            .iter()
            .filter(|i| {
                let texts = [&i.name, &i.group, &i.detail].into_iter().chain(&i.tags).chain(&i.notes);
                self.home.section.is_none_or(|s| s == i.kind)
                    && texts.into_iter().any(|t| t.to_lowercase().contains(&query))
            })
            .collect();
        let mut lines = Vec::new();
        let mut add = |kind: Option<Kind>, name: &str, items: &[&'a Item]| {
            let default = !query.is_empty() || is_open_by_default(kind, items.len());
            let is_open = default != self.home.toggled.contains(&(kind, name.into()));
            let place = Place::Group(kind, name.into());
            lines.push(Line { place, item: None, count: items.len(), is_open });
            if is_open {
                lines.extend(items.iter().map(|i| {
                    let place = Place::Item(kind, i.id.clone());
                    Line { place, item: Some(*i), count: 0, is_open: false }
                }));
            }
        };
        if query.is_empty() && self.home.section.is_none() {
            let mut recent: Vec<&Item> = self.items.iter().filter(|i| i.last_used.is_some()).collect();
            recent.sort_by_key(|i| std::cmp::Reverse(i.last_used));
            recent.truncate(RECENT);
            if !recent.is_empty() {
                add(None, "Recent", &recent);
            }
        }
        let mut found = found;
        found.sort_by_key(|i| KINDS.iter().position(|k| *k == i.kind));
        for group in found.chunk_by(|a, b| a.kind == b.kind && a.group == b.group) {
            add(Some(group[0].kind), &group[0].group, group);
        }
        lines
    }

    /// Where the cursor is, even if the list has changed.
    fn position(&self, lines: &[Line]) -> usize {
        let known = self.home.chosen.as_ref().and_then(|c| lines.iter().position(|l| l.place == *c));
        known.unwrap_or(self.home.cursor.at.min(lines.len().saturating_sub(1)))
    }

    pub fn chosen_item(&self) -> Option<&Item> {
        let lines = self.lines();
        lines.get(self.position(&lines))?.item
    }

    fn step_home(&mut self, by: isize) {
        let lines = self.lines();
        let mut at = Cursor::new(self.position(&lines));
        at.step(by, lines.len());
        self.choose_line(at.at);
    }

    fn choose_line(&mut self, at: usize) {
        let place = self.lines().get(at).map(|l| l.place.clone());
        let id = |place: &Option<Place>| match place {
            Some(Place::Item(_, id)) => Some(id.clone()),
            _ => None,
        };
        if id(&place) != id(&self.home.chosen) {
            self.home.scroll.set(0);
        }
        (self.home.cursor.at, self.home.chosen) = (at, place);
        self.load_project();
    }

    /// Opens a connection, or opens and closes a group.
    fn open_line(&mut self) {
        let lines = self.lines();
        let at = self.position(&lines);
        match lines.get(at) {
            Some(Line { item: Some(item), .. }) => {
                let item = (*item).clone();
                self.open_here(&item, &Default::default());
            }
            Some(Line { place: Place::Group(kind, name), .. }) => {
                let group = (*kind, name.clone());
                if !self.home.toggled.remove(&group) {
                    self.home.toggled.insert(group);
                }
                self.choose_line(at);
            }
            _ => {}
        }
    }

    fn turn_section(&mut self, by: isize) {
        let sections = self.sections();
        let at = sections.iter().position(|s| *s == self.home.section).unwrap_or(0) as isize;
        self.choose_section(sections[(at + by).rem_euclid(sections.len() as isize) as usize]);
    }

    fn choose_section(&mut self, section: Option<Kind>) {
        (self.home.section, self.home.chosen) = (section, None);
        // The title of a group that is closed, or the first connection of one that is open.
        let first = self.lines().iter().position(|l| l.item.is_some()).filter(|i| *i == 1).unwrap_or(0);
        self.choose_line(first);
    }

    fn sections(&self) -> Vec<Option<Kind>> {
        let present = KINDS.into_iter().filter(|k| self.items.iter().any(|i| i.kind == *k));
        std::iter::once(None).chain(present.map(Some)).collect()
    }

    pub fn home_key(&mut self, key: KeyEvent) -> bool {
        if let Some(by) =
            movement(&key, 10).filter(|_| !matches!(key.code, KeyCode::Home | KeyCode::End) || !self.home.searching)
        {
            self.home.searching = false;
            self.step_home(by);
            return true;
        }
        if self.home.searching {
            match key.code {
                KeyCode::Esc => (self.home.searching, self.home.query) = (false, search_field()),
                KeyCode::Enter | KeyCode::Tab => self.home.searching = false,
                _ => {
                    if self.home.query.input(key) {
                        self.home.toggled.clear();
                        self.home.chosen = None;
                        // The first one found, under the title of its group.
                        self.choose_line(1);
                    }
                }
            }
            return true;
        }
        match key.code {
            KeyCode::Left => self.turn_section(-1),
            KeyCode::Right => self.turn_section(1),
            KeyCode::Tab => scroll(&self.home.scroll, 5),
            KeyCode::BackTab => scroll(&self.home.scroll, -5),
            KeyCode::Esc => self.home.query = search_field(),
            _ => return false,
        }
        true
    }

    pub fn home_commands(&self) -> Vec<Command> {
        let mut commands = Vec::new();
        match self.chosen_item() {
            Some(item) => commands = self.item_commands(item),
            None => commands.push(Command::new(&["Enter"], "Open or close", App::open_line)),
        }
        let at = usize::from(!commands.is_empty());
        let mut others = vec![
            Command::new(&["/"], "Search", |app| app.home.searching = true),
            Command::new(&["n"], "New", App::new_connection),
            Command::new(&["r"], "Refresh", |app| app.refresh(app.sources())),
        ];
        commands.insert(at, others.remove(0));
        commands.extend(others);
        commands
    }

    /// The sources of what the section shows.
    fn sources(&self) -> Vec<String> {
        let wanted = match self.home.section {
            Some(Kind::Service) => Some(Kind::Container),
            other => other,
        };
        let sources = self.catalog.iter().flat_map(|c| c.sources());
        sources.filter(|(_, kind)| wanted.is_none_or(|w| w == *kind)).map(|(id, _)| id).collect()
    }

    pub fn draw_home(&self, ui: &mut Ui, area: Rect) {
        let search = Rect { width: area.width.min(60), height: 1, ..area };
        ui.input(search, &self.home.query, self.home.searching);
        ui.hit(search, act(|app| app.home.searching = true));
        let note = match self.catalog.as_ref().map(|c| c.unreadable()) {
            Some(count) if count > 0 => format!("{count} entries are not readable with this vault key"),
            _ => String::new(),
        };
        let right = Rect { x: search.right() + 2, width: area.width.saturating_sub(search.width + 2), ..search };
        ui.put(right, note.fg(FAINT));
        self.draw_sections(ui, Rect { y: area.y + 2, height: 1, ..area });
        let body = Rect { y: area.y + 4, height: area.height.saturating_sub(4), ..area };
        let (list, details) = if area.width >= WIDE {
            let left = area.width * 11 / 20;
            (Rect { width: left, ..body }, Some(Rect { x: body.x + left + 1, width: body.width - left - 1, ..body }))
        } else if area.height >= TALL {
            let top = body.height / 2;
            (Rect { height: top, ..body }, Some(Rect { y: body.y + top + 1, height: body.height - top - 1, ..body }))
        } else {
            (body, None)
        };
        self.draw_list(ui, list);
        if let Some(details) = details {
            ui.fill(details, LAYER);
            if let Some(item) = self.chosen_item() {
                self.draw_details(item, ui, details.inner(Margin::new(2, 1)));
            }
            ui.wheel(details, |app, by| scroll(&app.home.scroll, by));
        }
    }

    fn draw_sections(&self, ui: &mut Ui, area: Rect) {
        let sections = self.sections();
        let name = |section: Option<Kind>| section.map_or("All", kind_name);
        let widths: Vec<u16> = sections.iter().map(|s| name(*s).width() as u16 + 3).collect();
        // When they do not fit, the ones before the chosen one give way.
        let at = sections.iter().position(|s| *s == self.home.section).unwrap_or(0);
        let mut first = 0;
        while first < at && widths[first..=at].iter().sum::<u16>() > area.width {
            first += 1;
        }
        let mut x = area.x;
        for (section, width) in sections.into_iter().zip(widths).skip(first) {
            let place = Rect { x, width: width - 1, ..area };
            if place.right() > area.right() {
                break;
            }
            let is_here = section == self.home.section;
            let style = match (is_here, ui.is_over(place)) {
                (true, _) => Style::new().fg(BASE).bg(ACCENT),
                (false, true) => Style::new().fg(TEXT).bg(HOVER),
                (false, false) => Style::new().fg(DIM).bg(CARD),
            };
            ui.put(place, Span::styled(format!(" {} ", name(section)), style));
            ui.hit(place, act(move |app| app.choose_section(section)));
            x += width;
        }
    }

    fn draw_list(&self, ui: &mut Ui, area: Rect) {
        let lines = self.lines();
        if lines.is_empty() {
            let text = if self.items.is_empty() { "No connections yet: n makes one." } else { "Nothing found." };
            ui.put(Rect { height: 1, ..area }, text.fg(DIM));
        }
        ui.wheel(area, |app, by| app.step_home(by));
        // The list may have changed since the last key.
        let cursor = &self.home.cursor;
        let at = self.position(&lines);
        let window = cursor.window_at(at, area.height, lines.len());
        for (i, y) in window.clone().zip(area.y..) {
            let place = Rect { y, height: 1, width: area.width.saturating_sub(1), ..area };
            match &lines[i] {
                Line { item: Some(item), .. } => self.draw_item(item, ui, place),
                Line { place: Place::Group(kind, name), count, is_open, .. } => {
                    let mark = if *is_open { "▾" } else { "▸" };
                    let mut spans = vec![format!("{mark} ").fg(FAINT)];
                    match kind.filter(|k| self.home.section != Some(*k) || name.is_empty()) {
                        Some(kind) if name.is_empty() => spans.push(kind_name(kind).fg(DIM).bold()),
                        Some(kind) => {
                            spans.extend([format!("{} · ", kind_name(kind)).fg(FAINT), name.clone().fg(DIM).bold()]);
                        }
                        None => spans.push(name.clone().fg(DIM).bold()),
                    }
                    spans.push(format!("  {count}").fg(FAINT));
                    ui.put(place, spans);
                }
                Line { .. } => {}
            }
            if i == at {
                ui.fill(place, SELECTED);
                ui.put(Rect { width: 1, ..place }, "▌".fg(ACCENT).bg(SELECTED));
            } else if ui.is_over(place) {
                ui.fill(place, CARD);
            }
            let choose = move |app: &mut App| {
                app.home.searching = false;
                app.choose_line(i);
            };
            let is_item = lines[i].item.is_some();
            ui.hits.push(Hit {
                area: place,
                click: act(move |app| {
                    choose(app);
                    if !is_item {
                        app.open_line();
                    }
                }),
                double: is_item.then(|| act(App::open_line)),
                menu: is_item.then(|| {
                    act(move |app: &mut App| {
                        choose(app);
                        app.show_item_menu();
                    })
                }),
            });
        }
        ui.scrollbar(area, window.start, lines.len());
    }

    fn draw_item(&self, item: &Item, ui: &mut Ui, area: Rect) {
        let mut right = Vec::new();
        if self.ports.has(&item.id) {
            right.push(" ⇄".fg(GOOD));
        }
        if let Some(state) = &item.state {
            right.push(format!(" {}", state.text).fg(FAINT));
        }
        if item.production {
            right.push(" PROD".fg(BAD).bold());
        }
        let right = ratatui::text::Line::from(right);
        let end = (right.width() as u16).min(area.width / 2);
        let mark = if self.many.has(&item.id) { "✓".fg(ACCENT) } else { " ".into() };
        let name = (area.width / 2).max(10);
        ui.put(Rect { width: 4, ..area }, vec!["  ".into(), mark]);
        ui.put(Rect { x: area.x + 3, width: 2, ..area }, dot(item));
        let color = if item.blocked.is_some() { FAINT } else { TEXT };
        ui.put(Rect { x: area.x + 5, width: name.saturating_sub(5), ..area }, item.name.clone().fg(color));
        let rest = Rect { x: area.x + name + 1, width: area.width.saturating_sub(name + 1 + end), ..area };
        ui.put(rest, item.detail.clone().fg(FAINT));
        ui.put(Rect { x: area.right().saturating_sub(end), width: end, ..area }, right);
    }
}
