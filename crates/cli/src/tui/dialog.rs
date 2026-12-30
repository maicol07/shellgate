//! What appears in front of a screen: menus, questions and forms.

use std::rc::Rc;

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
};
use ratatui_textarea::TextArea;
use unicode_width::UnicodeWidthStr;

use super::{
    App,
    ui::{
        ACCENT, Act, BAD, CARD, Command, Cursor, DIM, FAINT, HOVER, SELECTED, TEXT, Ui, act, movement, text_area, wrap,
    },
};

pub enum Dialog {
    Menu(Box<Menu>),
    Ask(Ask),
    Form(Form),
}

/// A line of a menu, or of the settings.
#[derive(Clone)]
pub struct Row {
    pub mark: Option<(&'static str, Color)>,
    pub text: String,
    pub detail: String,
    /// `None` for what is only to read.
    pub run: Option<Act>,
    /// The menu stays open.
    pub stays: bool,
    /// Other things to do on this line.
    pub more: Vec<Command>,
    /// The keys that choose this line from any other.
    pub keys: Vec<KeyEvent>,
}

impl From<&Command> for Row {
    fn from(command: &Command) -> Self {
        let keys = command.keys.clone();
        Self { run: Some(command.run.clone()), keys, ..Self::note(&command.label, command.key_name()) }
    }
}

impl Row {
    pub fn new(text: impl Into<String>, detail: impl Into<String>, run: impl Fn(&mut App) + 'static) -> Self {
        Self { run: Some(act(run)), ..Self::note(text, detail) }
    }

    pub fn note(text: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            mark: None,
            text: text.into(),
            detail: detail.into(),
            run: None,
            stays: false,
            more: Vec::new(),
            keys: Vec::new(),
        }
    }

    pub fn marked(self, mark: &'static str, color: Color) -> Self {
        Self { mark: Some((mark, color)), ..self }
    }

    /// For choices where one is the present one.
    pub fn chosen(self, is_chosen: bool) -> Self {
        if is_chosen { self.marked("●", ACCENT) } else { self.marked("○", FAINT) }
    }

    pub fn stays(self) -> Self {
        Self { stays: true, ..self }
    }

    /// Where the details start, so that they are one under the other.
    pub fn column(rows: &[Self]) -> usize {
        let texts = rows.iter().filter(|r| !r.detail.is_empty() && r.keys.is_empty());
        texts.map(|r| r.text.width()).filter(|w| *w <= 40).max().unwrap_or(0)
    }

    pub fn draw(&self, ui: &mut Ui, area: Rect, is_selected: bool, column: usize) {
        let mut spans = vec![Span::raw(" ")];
        if let Some((mark, color)) = self.mark {
            spans.push(Span::styled(format!("{mark} "), color));
        }
        let color = if self.run.is_some() { TEXT } else { DIM };
        spans.push(Span::styled(self.text.clone(), color));
        let gap = column.saturating_sub(self.text.width());
        let is_command = !self.keys.is_empty();
        if !self.detail.is_empty() && !is_command {
            spans.push(Span::styled(format!("{:gap$}  {}", "", self.detail), FAINT));
        }
        ui.put(area, spans);
        if is_command {
            let width = self.detail.width() as u16 + 1;
            ui.put(Rect { x: area.right().saturating_sub(width), width, ..area }, self.detail.clone().fg(ACCENT));
        }
        if self.run.is_some() && is_selected {
            ui.fill(area, SELECTED);
        } else if self.run.is_some() && ui.is_over(area) {
            ui.fill(area, HOVER);
        }
    }

    fn width(&self, column: usize) -> usize {
        let detail = if self.detail.is_empty() { 0 } else { self.detail.width() + 2 };
        self.text.width().max(if detail > 0 { column } else { 0 }) + detail + 5
    }
}

type Rows = Rc<dyn Fn(&App) -> Vec<Row>>;

/// The rows follow the state of the program while the menu is open.
pub struct Menu {
    pub title: String,
    pub rows: Rows,
    pub cursor: Cursor,
    /// Present when the user can type to find a row.
    pub filter: Option<TextArea<'static>>,
}

impl Menu {
    fn shown(&self, app: &App) -> Vec<Row> {
        let mut rows = (self.rows)(app);
        if let Some(filter) = &self.filter {
            let wanted = filter.lines()[0].to_lowercase();
            rows.retain(|r| format!("{} {}", r.text, r.detail).to_lowercase().contains(&wanted));
        }
        rows
    }
}

pub struct Ask {
    pub title: String,
    pub text: Vec<Line<'static>>,
    pub scroll: Cursor,
    pub yes: String,
    pub run: Act,
    /// Whether Enter means yes. It starts from no when something could be lost.
    pub is_yes: bool,
}

pub enum Input {
    Text(Box<TextArea<'static>>),
    Lines(Box<TextArea<'static>>),
    Choice(Vec<String>, usize),
    Switch(bool),
}

/// The condition of a field that is never shown: it only keeps its value.
pub const NEVER: (usize, usize) = (0, usize::MAX);

pub struct Field {
    pub label: String,
    pub hint: String,
    pub input: Input,
    /// Only while another field, by index, has this choice.
    pub only: Option<(usize, usize)>,
}

impl Field {
    pub fn text(label: &str, value: &str, hint: &str) -> Self {
        Self::new(label, hint, Input::Text(Box::new(text_area(value, ""))))
    }

    pub fn secret(label: &str) -> Self {
        let mut area = text_area("", "");
        area.set_mask_char('•');
        Self::new(label, "", Input::Text(Box::new(area)))
    }

    pub fn lines(label: &str, value: &str) -> Self {
        Self::new(label, "", Input::Lines(Box::new(text_area(value, ""))))
    }

    pub fn choice(label: &str, options: Vec<String>, at: usize) -> Self {
        Self::new(label, "", Input::Choice(options, at))
    }

    pub fn switch(label: &str, on: bool) -> Self {
        Self::new(label, "", Input::Switch(on))
    }

    fn new(label: &str, hint: &str, input: Input) -> Self {
        Self { label: label.into(), hint: hint.into(), input, only: None }
    }

    /// What the user has typed.
    pub fn value(&self) -> String {
        match &self.input {
            Input::Text(area) | Input::Lines(area) => area.lines().join("\n"),
            _ => String::new(),
        }
    }

    pub fn index(&self) -> usize {
        match &self.input {
            Input::Choice(_, at) => *at,
            Input::Switch(on) => usize::from(*on),
            _ => 0,
        }
    }

    fn height(&self) -> u16 {
        if matches!(self.input, Input::Lines(_)) { 4 } else { 1 }
    }
}

type Submit = Rc<dyn Fn(&mut App, &Form)>;

pub struct Form {
    /// Tells this form from the next one, while something slow is running.
    pub id: usize,
    pub title: String,
    pub fields: Vec<Field>,
    pub focus: usize,
    pub yes: String,
    /// It calls [`App::end_form`] when it has finished.
    pub submit: Submit,
    pub error: String,
    pub busy: bool,
}

impl Form {
    fn is_shown(&self, index: usize) -> bool {
        self.fields[index].only.is_none_or(|(field, choice)| self.fields[field].index() == choice)
    }

    /// The next field that is shown, or the button after the last one.
    fn step(&mut self, by: isize) {
        let count = self.fields.len() + 1;
        loop {
            self.focus = (self.focus as isize + by).rem_euclid(count as isize) as usize;
            if self.focus == self.fields.len() || self.is_shown(self.focus) {
                return;
            }
        }
    }
}

impl App {
    pub fn menu(&mut self, title: impl Into<String>, rows: impl Fn(&App) -> Vec<Row> + 'static) {
        let rows = Rc::new(rows);
        let mut cursor = Cursor::default();
        // From the present choice, or from the first line that does something.
        let now = rows(self);
        let present = now.iter().position(|r| r.run.is_some() && r.mark.is_some_and(|(m, _)| m == "●"));
        cursor.at = present.or_else(|| now.iter().position(|r| r.run.is_some())).unwrap_or(0);
        self.dialogs.push(Dialog::Menu(Box::new(Menu { title: title.into(), rows, cursor, filter: None })));
    }

    /// A menu that is long enough to need a search.
    pub fn search_menu(&mut self, title: impl Into<String>, rows: impl Fn(&App) -> Vec<Row> + 'static) {
        self.menu(title, rows);
        if let Some(Dialog::Menu(menu)) = self.dialogs.last_mut() {
            menu.filter = Some(text_area("", "Type to search"));
        }
    }

    /// `text` is in lines that can be longer than the window.
    pub fn ask(&mut self, title: impl Into<String>, text: &str, yes: &str, run: impl Fn(&mut App) + 'static) {
        self.dialogs.push(Dialog::Ask(Ask {
            title: title.into(),
            text: text.lines().map(|l| Line::from(l.to_string())).collect(),
            scroll: Cursor::default(),
            yes: yes.into(),
            run: act(run),
            is_yes: false,
        }));
    }

    pub fn form(
        &mut self,
        title: impl Into<String>,
        yes: &str,
        fields: Vec<Field>,
        submit: impl Fn(&mut App, &Form) + 'static,
    ) {
        self.count += 1;
        self.dialogs.push(Dialog::Form(Form {
            id: self.count,
            title: title.into(),
            fields,
            focus: 0,
            yes: yes.into(),
            submit: Rc::new(submit),
            error: String::new(),
            busy: false,
        }));
    }

    /// Closes the form, or shows why it cannot be.
    pub fn end_form(&mut self, id: usize, result: Result<(), String>) {
        let found = self.dialogs.iter().position(|d| matches!(d, Dialog::Form(f) if f.id == id));
        match (found, result) {
            (Some(at), Ok(())) => drop(self.dialogs.remove(at)),
            (Some(at), Err(error)) => {
                if let Dialog::Form(form) = &mut self.dialogs[at] {
                    (form.error, form.busy) = (error, false);
                }
            }
            // The user has not waited.
            (None, Err(error)) => self.fail(error),
            (None, Ok(())) => {}
        }
    }

    /// Runs what is slow for a form, then closes it.
    pub fn submit<T: Send + 'static>(
        &mut self,
        form: &Form,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut App, T) + 'static,
    ) {
        let id = form.id;
        if let Some(Dialog::Form(form)) = self.dialogs.last_mut() {
            (form.busy, form.error) = (true, String::new());
        }
        self.work(form.title.clone(), work, move |app, result| match result {
            Ok(value) => {
                app.end_form(id, Ok(()));
                done(app, value);
            }
            Err(error) => app.end_form(id, Err(error)),
        });
    }

    fn send_form(&mut self) {
        // Out of the list while it runs, so that it can change it.
        let Some(Dialog::Form(form)) = self.dialogs.pop() else { return };
        let (place, submit) = (self.dialogs.len(), form.submit.clone());
        if form.busy {
            return self.dialogs.push(Dialog::Form(form));
        }
        let id = form.id;
        let copy = Form {
            fields: Vec::new(),
            title: form.title.clone(),
            yes: String::new(),
            error: String::new(),
            submit: submit.clone(),
            ..form
        };
        self.dialogs.insert(place, Dialog::Form(copy));
        submit(self, &form);
        let slot = self.dialogs.iter_mut().find(|d| matches!(d, Dialog::Form(f) if f.id == id));
        if let Some(Dialog::Form(slot)) = slot {
            let (error, busy) = (std::mem::take(&mut slot.error), slot.busy);
            *slot = Form { error, busy, ..form };
        }
    }

    pub fn top_form(&mut self) -> Option<&mut Form> {
        self.dialogs.iter_mut().rev().find_map(|d| if let Dialog::Form(f) = d { Some(f) } else { None })
    }

    fn close(&mut self) {
        self.dialogs.pop();
    }

    fn choose_row(&mut self, index: usize) {
        let Some(Dialog::Menu(menu)) = self.dialogs.last() else { return };
        let Some(row) = menu.shown(self).get(index).cloned() else { return };
        let Some(run) = row.run else { return };
        if let Some(Dialog::Menu(menu)) = self.dialogs.last_mut() {
            menu.cursor.at = index;
        }
        if !row.stays {
            self.close();
        }
        run(self);
    }

    /// Goes to the next line that does something. When there is none, the text scrolls.
    fn step_menu(&mut self, by: isize) {
        let Some(Dialog::Menu(menu)) = self.dialogs.last() else { return };
        let rows = menu.shown(self);
        let Some(Dialog::Menu(menu)) = self.dialogs.last_mut() else { return };
        let from = menu.cursor.at;
        menu.cursor.step(by, rows.len());
        let ahead = |i: &usize| rows[*i].run.is_some();
        let at = menu.cursor.at;
        let found = match by < 0 {
            true => (0..=at).rev().find(ahead).or_else(|| (at..from).find(ahead)),
            false => (at..rows.len()).find(ahead).or_else(|| (from..at).rev().find(ahead)),
        };
        if let Some(found) = found {
            menu.cursor.at = found;
        } else if rows.iter().any(|r| r.run.is_some()) {
            menu.cursor.at = from;
        }
    }

    pub fn dialog_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let moved = movement(&key, 10);
        match self.dialogs.last_mut() {
            Some(Dialog::Menu(menu)) => {
                let (at, has_filter) = (menu.cursor.at, menu.filter.is_some());
                match key.code {
                    KeyCode::Esc => self.close(),
                    KeyCode::Enter => self.choose_row(at),
                    _ if moved.is_some() => self.step_menu(moved.unwrap_or(0)),
                    _ if has_filter => {
                        if menu.filter.as_mut().is_some_and(|f| f.input(key)) {
                            menu.cursor.at = 0;
                            // The first result may be only to read.
                            self.step_menu(0);
                        }
                    }
                    KeyCode::Char(' ') => self.choose_row(at),
                    _ => {
                        let Some(Dialog::Menu(menu)) = self.dialogs.last() else { return };
                        let rows = menu.shown(self);
                        let more = rows.get(at).into_iter().flat_map(|r| &r.more);
                        let found = more.clone().find(|c| c.keys.contains(&key)).map(|c| c.run.clone());
                        if let Some(run) = found {
                            run(self);
                        } else if let Some(index) = rows.iter().position(|r| r.keys.contains(&key)) {
                            self.choose_row(index);
                        } else if key.code == KeyCode::Char('q') {
                            self.close();
                        }
                    }
                }
            }
            Some(Dialog::Ask(ask)) => match key.code {
                KeyCode::Esc | KeyCode::Char('n' | 'q') => self.close(),
                KeyCode::Char('y') => self.answer(),
                KeyCode::Enter if ask.is_yes => self.answer(),
                KeyCode::Enter => self.close(),
                KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => ask.is_yes = !ask.is_yes,
                _ => ask.scroll.step(moved.unwrap_or(0), usize::MAX),
            },
            Some(Dialog::Form(form)) => {
                let on_button = form.focus == form.fields.len();
                match key.code {
                    KeyCode::Esc => return self.close(),
                    _ if form.busy => return,
                    KeyCode::Tab => return form.step(1),
                    KeyCode::BackTab => return form.step(-1),
                    KeyCode::Char('s') if ctrl => return self.send_form(),
                    KeyCode::Enter if on_button => return self.send_form(),
                    _ if on_button => return form.step(moved.unwrap_or(0).signum()),
                    _ => {}
                }
                let is_last = (form.focus + 1..form.fields.len()).all(|i| !form.is_shown(i));
                match (&mut form.fields[form.focus].input, key.code) {
                    (Input::Lines(area), _) => drop(area.input(key)),
                    (_, KeyCode::Up) => form.step(-1),
                    (_, KeyCode::Down) => form.step(1),
                    (Input::Text(_), KeyCode::Enter) if is_last => self.send_form(),
                    (Input::Text(_), KeyCode::Enter) => form.step(1),
                    (Input::Text(area), _) => drop(area.input(key)),
                    (Input::Switch(on), KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Left | KeyCode::Right) => {
                        *on = !*on;
                    }
                    (Input::Choice(_, at), KeyCode::Left) => *at = at.saturating_sub(1),
                    (Input::Choice(options, at), KeyCode::Right) => *at = (*at + 1).min(options.len() - 1),
                    (Input::Choice(..), KeyCode::Char(' ') | KeyCode::Enter) => self.open_choice(),
                    _ => {}
                }
            }
            None => {}
        }
    }

    pub fn dialog_paste(&mut self, text: &str) {
        match self.dialogs.last_mut() {
            Some(Dialog::Menu(menu)) => {
                if let Some(filter) = &mut menu.filter {
                    filter.insert_str(one_line(text));
                }
            }
            Some(Dialog::Form(form)) if !form.busy => match form.fields.get_mut(form.focus).map(|f| &mut f.input) {
                Some(Input::Text(area)) => drop(area.insert_str(one_line(text))),
                Some(Input::Lines(area)) => drop(area.insert_str(text)),
                _ => {}
            },
            _ => {}
        }
    }

    fn answer(&mut self) {
        if let Some(Dialog::Ask(ask)) = self.dialogs.pop() {
            (ask.run)(self);
        }
    }

    /// The options of the field with the focus, in a menu.
    fn open_choice(&mut self) {
        let Some(form) = self.top_form() else { return };
        let Some(field) = form.fields.get(form.focus) else { return };
        let Input::Choice(options, at) = &field.input else { return };
        let (label, options, at) = (field.label.clone(), options.clone(), *at);
        self.search_menu(label, move |_| {
            let row = |(i, option): (usize, &String)| {
                let choose = move |app: &mut App| {
                    if let Some(form) = app.top_form()
                        && let Some(Field { input: Input::Choice(_, at), .. }) = form.fields.get_mut(form.focus)
                    {
                        *at = i;
                    }
                };
                Row::new(option, "", choose).chosen(i == at)
            };
            options.iter().enumerate().map(row).collect()
        });
    }

    pub fn draw_dialog(&self, dialog: &Dialog, ui: &mut Ui) {
        match dialog {
            Dialog::Menu(menu) => self.draw_menu(menu, ui),
            Dialog::Ask(ask) => draw_ask(ask, ui),
            Dialog::Form(form) => draw_form(form, ui),
        }
    }

    fn draw_menu(&self, menu: &Menu, ui: &mut Ui) {
        let rows = menu.shown(self);
        let extra = if menu.filter.is_some() { 2 } else { 0 };
        let more = rows.get(menu.cursor.at).map(|r| r.more.clone()).unwrap_or_default();
        // Room for the buttons, even when only some of the lines have them.
        let has_more = rows.iter().any(|r| !r.more.is_empty());
        let footer = if has_more { 2 } else { 0 };
        let column = Row::column(&rows);
        let widest = rows.iter().map(|r| r.width(column)).max().unwrap_or(0).max(menu.title.width() + 4);
        let width = widest.clamp(44, 100) as u16;
        let area = ui.modal(&menu.title, width, rows.len() as u16 + extra + footer, act(App::close));
        let mut list = Rect { height: area.height.saturating_sub(footer), ..area };
        if let Some(filter) = &menu.filter {
            ui.input(Rect { height: 1, ..area }, filter, true);
            list = Rect { y: list.y + 2, height: list.height.saturating_sub(2), ..list };
        }
        ui.wheel(list, |app, by| app.step_menu(by));
        let window = menu.cursor.window(list.height, rows.len());
        for (i, y) in window.clone().zip(list.y..) {
            let place = Rect { y, height: 1, width: list.width.saturating_sub(1), ..list };
            rows[i].draw(ui, place, i == menu.cursor.at, column);
            if rows[i].run.is_some() {
                ui.hit(place, act(move |app| app.choose_row(i)));
            }
        }
        ui.scrollbar(list, window.start, rows.len());
        let mut x = area.x;
        for command in &more {
            x += ui.button(x, area.bottom().saturating_sub(1), command, false) + 1;
        }
    }
}

fn one_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().into()
}

fn buttons(ui: &mut Ui, area: Rect, yes: &str, key: &str, is_yes: bool, confirm: Act) {
    let y = area.bottom().saturating_sub(1);
    let yes = Command::new(&[key], yes, move |app| confirm(app));
    let no = Command::new(&["Esc"], "Cancel", App::close);
    let x = area.x + ui.button(area.x, y, &yes, is_yes) + 1;
    ui.button(x, y, &no, false);
}

fn draw_ask(ask: &Ask, ui: &mut Ui) {
    let width = ask.text.iter().map(Line::width).max().unwrap_or(0).max(ask.title.width() + 4).clamp(44, 96);
    let width = width.min(usize::from(ui.frame.area().width).saturating_sub(5));
    let mut lines = Vec::new();
    for line in &ask.text {
        let style = line.style;
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        lines.extend(wrap(&text, width).into_iter().map(|l| Line::styled(l, style)));
    }
    let area = ui.modal(&ask.title, width as u16 + 1, lines.len() as u16 + 2, act(|_| {}));
    let text = Rect { height: area.height.saturating_sub(2), ..area };
    let last = lines.len().saturating_sub(text.height.into());
    let first = ask.scroll.at.min(last);
    for (line, y) in lines.iter().skip(first).zip(text.y..text.bottom()) {
        ui.put(Rect { y, height: 1, width: text.width.saturating_sub(1), ..text }, line.clone());
    }
    ui.scrollbar(text, first, lines.len());
    ui.wheel(text, move |app, by| {
        if let Some(Dialog::Ask(ask)) = app.dialogs.last_mut() {
            ask.scroll.at = first;
            ask.scroll.step(by, last + 1);
        }
    });
    buttons(ui, area, &ask.yes, "y", ask.is_yes, act(App::answer));
}

fn draw_form(form: &Form, ui: &mut Ui) {
    let shown: Vec<usize> = (0..form.fields.len()).filter(|i| form.is_shown(*i)).collect();
    let error = wrap(&form.error, 64);
    let rows = |field: &Field| field.height() + 2 + u16::from(!field.hint.is_empty());
    let height: u16 = shown.iter().map(|i| rows(&form.fields[*i])).sum::<u16>() + error.len() as u16 + 1;
    let area = ui.modal(&form.title, 64, height, act(|_| {}));
    // The field with the focus must be visible even in a small window.
    let space = area.height.saturating_sub(2);
    let before = |index: usize| shown.iter().filter(|i| **i < index).map(|i| rows(&form.fields[*i])).sum::<u16>();
    let focus = form.focus.min(form.fields.len().saturating_sub(1));
    let end = before(focus) + form.fields.get(focus).map_or(0, rows);
    let skipped = end.saturating_sub(space);
    for &index in &shown {
        let field = &form.fields[index];
        let Some(top) = before(index).checked_sub(skipped).map(|r| area.y + r) else { continue };
        let is_focused = index == form.focus && !form.busy;
        let line = |y: u16, height: u16| Rect { y, height, ..area };
        if top + 1 + field.height() > area.bottom().saturating_sub(1) {
            break;
        }
        ui.put(line(top, 1), field.label.clone().fg(if is_focused { ACCENT } else { DIM }));
        let place = line(top + 1, field.height());
        match &field.input {
            Input::Text(input) | Input::Lines(input) => ui.input(place, input, is_focused),
            Input::Choice(options, at) => {
                let text = options.get(*at).cloned().unwrap_or_default();
                ui.put(Rect { x: place.x + 1, width: place.width - 4, ..place }, text.fg(TEXT));
                ui.put(Rect { x: place.right() - 2, width: 1, ..place }, "▾".fg(ACCENT));
                ui.fill(place, if is_focused || ui.is_over(place) { HOVER } else { CARD });
            }
            Input::Switch(on) => {
                let (mark, word) = if *on { ("━●".fg(ACCENT), "Yes") } else { ("●━".fg(FAINT), "No") };
                ui.put(place, vec![mark, Span::raw(format!(" {word}"))]);
                if is_focused || ui.is_over(place) {
                    ui.fill(place, HOVER);
                }
            }
        }
        if !field.hint.is_empty() {
            ui.put(line(top + 1 + field.height(), 1), field.hint.clone().fg(FAINT));
        }
        ui.hit(
            place,
            act(move |app| {
                let Some(form) = app.top_form().filter(|f| !f.busy) else { return };
                form.focus = index;
                match &mut form.fields[index].input {
                    Input::Switch(on) => *on = !*on,
                    Input::Choice(..) => app.open_choice(),
                    _ => {}
                }
            }),
        );
    }
    let bottom = area.bottom().saturating_sub(2 + error.len() as u16);
    for (text, y) in error.into_iter().zip(bottom..) {
        ui.put(Rect { y, height: 1, ..area }, Span::styled(text, Style::new().fg(BAD)));
    }
    if form.busy {
        let text = format!("{} Working…", ui.spinner());
        ui.put(Rect { y: area.bottom() - 1, height: 1, ..area }, text.fg(ACCENT));
    } else {
        buttons(ui, area, &form.yes, "^s", form.focus == form.fields.len(), act(App::send_form));
    }
}
