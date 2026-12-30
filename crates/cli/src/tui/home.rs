//! The list of the connections.

use std::{cell::Cell, collections::HashSet};

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Margin, Rect},
    style::{Style, Stylize},
    text::Span,
};
use ratatui_textarea::TextArea;
use shellgate_core::{Branch, Item, Kind, add_empty, tree};
use unicode_width::UnicodeWidthStr;

use super::{
    App,
    dialog::Row,
    ui::{
        ACCENT, BAD, BASE, CARD, Command, Cursor, DIM, FAINT, GOOD, HOVER, Hit, LAYER, SELECTED, TEXT, Ui, act,
        movement, scroll, text_area,
    },
};

const KINDS: [Kind; 8] =
    [Kind::Server, Kind::Container, Kind::Service, Kind::Kubernetes, Kind::Aws, Kind::Shell, Kind::Local, Kind::Other];
const RECENT: usize = 3;
/// Of each level of the list.
const INDENT: u16 = 2;
/// Below this width the details go under the list.
const WIDE: u16 = 100;
/// Below this height there is no room for them.
const TALL: u16 = 26;

/// A line of the list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Place {
    RecentTitle,
    Recent(String),
    /// By the id of its [`shellgate_core::Spot`].
    Branch(String),
}

struct Line<'a> {
    place: Place,
    name: String,
    /// `None` for a category, and for what only holds others.
    item: Option<&'a Item>,
    depth: u16,
    count: usize,
    /// `None` if there is nothing below.
    is_open: Option<bool>,
}

fn search_field() -> TextArea<'static> {
    text_area("", "Search by name, host, group or tag")
}

pub struct Home {
    query: TextArea<'static>,
    searching: bool,
    section: Option<Kind>,
    /// The branches whose state is not the usual one, by id.
    toggled: HashSet<String>,
    recent_closed: bool,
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
            // Most of the times the user already knows the name.
            searching: true,
            section: None,
            toggled: HashSet::new(),
            recent_closed: false,
            chosen: None,
            cursor: Cursor::default(),
            scroll: Cell::new(0),
            wanted: None,
        }
    }
}

impl Home {
    pub fn searching_ends(&mut self) {
        self.searching = false;
    }

    pub fn input(&mut self) -> Option<&mut TextArea<'static>> {
        self.searching.then_some(&mut self.query)
    }

    pub fn loaded(&mut self, items: &[Item]) {
        self.section.take_if(|s| items.iter().all(|i| i.kind != *s));
        if let Some(item) = self.wanted.take().and_then(|id| items.iter().find(|i| i.id == id)) {
            self.show(item);
        } else if self.chosen.is_none() {
            // The first connection, not the title above it.
            self.cursor.at = 1;
        }
    }

    fn show(&mut self, item: &Item) {
        (self.section, self.query) = (None, search_field());
        for spot in &item.place {
            // The categories are open unless they were closed, the systems the opposite.
            match spot.kind {
                None => self.toggled.remove(&spot.id),
                Some(_) => self.toggled.insert(spot.id.clone()),
            };
        }
        self.chosen = Some(Place::Branch(item.id.clone()));
    }

    fn query(&self) -> String {
        self.query.lines()[0].trim().to_lowercase()
    }

    fn is_open(&self, branch: &Branch) -> bool {
        // What is searched must be seen.
        let usual = branch.spot.kind.is_none() || self.section.is_some() || !self.query().is_empty();
        usual != self.toggled.contains(&branch.spot.id)
    }

    fn add<'a>(&self, branches: Vec<Branch<'a>>, depth: u16, lines: &mut Vec<Line<'a>>) {
        for branch in branches {
            let is_open = (!branch.children.is_empty()).then(|| self.is_open(&branch));
            let name = if branch.spot.name.is_empty() { "No category".into() } else { branch.spot.name };
            let place = Place::Branch(branch.spot.id);
            lines.push(Line { place, name, item: branch.item, depth, count: branch.count, is_open });
            if is_open == Some(true) {
                self.add(branch.children, depth + 1, lines);
            }
        }
    }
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

/// Whether what is below a line is shown.
fn mark(is_open: Option<bool>) -> Span<'static> {
    match is_open {
        Some(true) => "▾ ".fg(FAINT),
        Some(false) => "▸ ".fg(FAINT),
        None => "  ".into(),
    }
}

impl App {
    pub fn home_loaded(&mut self) {
        self.home.loaded(&self.items);
        // What was typed while the vault was being read.
        if self.home.chosen.is_none() && !self.home.query().is_empty() {
            self.choose_line(self.first_found());
        }
    }

    pub fn is_searching(&self) -> bool {
        self.page == super::Page::Connections && self.home.searching
    }

    fn lines(&self) -> Vec<Line<'_>> {
        let query = self.home.query();
        let mut lines = Vec::new();
        if query.is_empty() && self.home.section.is_none() {
            let mut recent: Vec<&Item> = self.items.iter().filter(|i| i.last_used.is_some()).collect();
            recent.sort_by_key(|i| std::cmp::Reverse(i.last_used));
            recent.truncate(RECENT);
            if !recent.is_empty() {
                let (count, is_open) = (recent.len(), Some(!self.home.recent_closed));
                let (place, name) = (Place::RecentTitle, "Recent".into());
                lines.push(Line { place, name, item: None, depth: 0, count, is_open });
            }
            if !self.home.recent_closed {
                lines.extend(recent.into_iter().map(|i| {
                    let (place, name) = (Place::Recent(i.id.clone()), i.name.clone());
                    Line { place, name, item: Some(i), depth: 1, count: 0, is_open: None }
                }));
            }
        }
        let mut branches = tree(&self.items, |i| {
            let texts = [&i.name, &i.group, &i.detail]
                .into_iter()
                .chain(&i.tags)
                .chain(&i.public_ip)
                .chain(&i.site)
                .chain(&i.notes);
            self.home.section.is_none_or(|s| s == i.kind)
                && texts.into_iter().any(|t| t.to_lowercase().contains(&query))
        });
        if query.is_empty()
            && self.home.section.is_none()
            && let Some(catalog) = &self.catalog
        {
            add_empty(&mut branches, &catalog.category_places());
        }
        self.home.add(branches, 0, &mut lines);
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

    /// What only holds others, by its id: a category, or an AWS profile that is not a connection.
    fn chosen_title(&self) -> Option<String> {
        let lines = self.lines();
        match lines.get(self.position(&lines)) {
            Some(Line { place: Place::Branch(id), item: None, .. }) => Some(id.clone()),
            _ => None,
        }
    }

    /// Everything that can be done with the chosen line.
    fn show_line_menu(&mut self) {
        let Some(id) = self.chosen_title() else { return self.show_item_menu() };
        let commands = self.title_commands(&id);
        if !commands.is_empty() {
            self.menu(self.title_name(&id), move |_| commands.iter().map(Row::from).collect());
        }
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
            Some(Place::Recent(id) | Place::Branch(id)) => Some(id.clone()),
            _ => None,
        };
        if id(&place) != id(&self.home.chosen) {
            self.home.scroll.set(0);
        }
        (self.home.cursor.at, self.home.chosen) = (at, place);
        self.load_project();
    }

    /// Opens a connection, or shows and hides what is below a title.
    fn open_line(&mut self) {
        let lines = self.lines();
        let line = lines.get(self.position(&lines));
        // A stack has no shell, but it has containers.
        let is_title = line.is_some_and(|l| l.is_open.is_some() && l.item.is_none_or(|i| i.blocked.is_some()));
        match line.and_then(|l| l.item).filter(|_| !is_title) {
            Some(item) => {
                let item = item.clone();
                self.open_here(&item, &Default::default());
            }
            None => self.unfold_line(),
        }
    }

    /// Shows or hides what is below a line.
    fn unfold_line(&mut self) {
        let lines = self.lines();
        let at = self.position(&lines);
        match lines.get(at).filter(|l| l.is_open.is_some()).map(|l| l.place.clone()) {
            Some(Place::RecentTitle) => self.home.recent_closed ^= true,
            Some(Place::Branch(id)) => {
                if !self.home.toggled.remove(&id) {
                    self.home.toggled.insert(id);
                }
            }
            _ => return,
        }
        self.choose_line(at);
    }

    fn turn_section(&mut self, by: isize) {
        let sections = self.sections();
        let at = sections.iter().position(|s| *s == self.home.section).unwrap_or(0) as isize;
        self.choose_section(sections[(at + by).rem_euclid(sections.len() as isize) as usize]);
    }

    fn choose_section(&mut self, section: Option<Kind>) {
        (self.home.section, self.home.chosen) = (section, None);
        self.home.toggled.clear();
        let first = self.first_found();
        self.choose_line(first);
    }

    /// The first connection that is not there only for what it holds.
    fn first_found(&self) -> usize {
        let is_found = |l: &Line| l.item.is_some_and(|i| self.home.section.is_none_or(|s| s == i.kind));
        self.lines().iter().position(is_found).unwrap_or(0)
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
                KeyCode::F(_) => return false,
                _ => {
                    if self.home.query.input(key) {
                        self.home.toggled.clear();
                        self.home.chosen = None;
                        self.choose_line(self.first_found());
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
        if self.home.searching {
            // The other keys are text.
            return vec![
                Command::new(&["Enter"], "Go to the list", |app| app.home.searching = false),
                Command::new(&["Esc"], "Clear", |app| (app.home.searching, app.home.query) = (false, search_field())),
            ];
        }
        let mut commands = Vec::new();
        let lines = self.lines();
        let line = lines.get(self.position(&lines));
        match line.and_then(|l| l.item) {
            Some(item) => {
                commands = self.item_commands(item);
                if line.is_some_and(|l| l.is_open.is_some()) {
                    let keys: &[&str] = if item.blocked.is_some() { &["Enter", "z"] } else { &["z"] };
                    let at = usize::from(item.blocked.is_none());
                    commands.insert(at, Command::new(keys, "Open or close", App::unfold_line));
                }
            }
            None => {
                commands.push(Command::new(&["Enter"], "Open or close", App::open_line));
                commands.extend(self.chosen_title().map(|id| self.title_commands(&id)).unwrap_or_default());
            }
        }
        let at = usize::from(!commands.is_empty());
        let mut others = vec![
            Command::new(&["/"], "Search", |app| app.home.searching = true),
            Command::new(&["n"], "New", App::new_connection),
            Command::new(&["r"], "Refresh", |app| app.refresh(app.sources())),
            Command::new(&["N"], "New category", |app| app.new_category(app.chosen_title())),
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
            } else if let Some(id) = self.chosen_title() {
                self.draw_title(&id, ui, details.inner(Margin::new(2, 1)));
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
                line @ Line { item: Some(item), .. } => self.draw_item(line, item, ui, place),
                Line { name, count, is_open, depth, .. } => {
                    let name = name.clone().bold();
                    let name = if *depth == 0 { name.fg(ACCENT) } else { name.fg(DIM) };
                    let spans = vec![mark(*is_open), name, format!("  {count}").fg(FAINT)];
                    ui.put(Rect { x: place.x + 1 + INDENT * depth, ..place }.intersection(place), spans);
                }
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
            let fold = place.x + 1 + INDENT * lines[i].depth;
            ui.hits.push(Hit {
                area: place,
                click: act(move |app| {
                    choose(app);
                    if !is_item {
                        app.open_line();
                    }
                }),
                double: is_item.then(|| act(App::open_line)),
                menu: Some(act(move |app: &mut App| {
                    choose(app);
                    app.show_line_menu();
                })),
            });
            if is_item && lines[i].is_open.is_some() {
                let unfold = act(move |app| {
                    choose(app);
                    app.unfold_line();
                });
                ui.hit(Rect { x: fold, width: 2, ..place }.intersection(place), unfold);
            }
        }
        ui.scrollbar(area, window.start, lines.len());
    }

    fn draw_item(&self, line: &Line, item: &Item, ui: &mut Ui, area: Rect) {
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
        // The state of a stack already says how many.
        if line.count > 0 && item.state.is_none() {
            right.push(format!(" {}", line.count).fg(DIM));
        }
        let right = ratatui::text::Line::from(right);
        let end = (right.width() as u16).min(area.width / 2);
        let many = if self.many.has(&item.id) { "✓".fg(ACCENT) } else { " ".into() };
        let name = (area.width / 2).max(10);
        let start = 1 + INDENT * line.depth;
        ui.put(Rect { x: area.x + start, width: 2, ..area }.intersection(area), mark(line.is_open));
        ui.put(Rect { x: area.x + start + 2, width: 2, ..area }.intersection(area), vec![dot(item), many]);
        let color = if item.blocked.is_some() { FAINT } else { TEXT };
        let text = Rect { x: area.x + start + 5, width: name.saturating_sub(start + 5), ..area };
        ui.put(text.intersection(area), item.name.clone().fg(color));
        let rest = Rect { x: area.x + name + 1, width: area.width.saturating_sub(name + 1 + end), ..area };
        ui.put(rest, item.summary().fg(FAINT));
        ui.put(Rect { x: area.right().saturating_sub(end), width: end, ..area }, right);
    }
}
