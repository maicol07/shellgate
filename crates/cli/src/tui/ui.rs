//! What the screens are drawn with: colors, texts, buttons, and the areas that answer to the mouse.

use std::{cell::Cell, ops::Range, rc::Rc};

use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::{Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Scrollbar, ScrollbarOrientation, ScrollbarState},
};
use ratatui_textarea::TextArea;
use shellgate_core::visible;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::App;

pub const BASE: Color = Color::Rgb(32, 32, 32);
pub const LAYER: Color = Color::Rgb(39, 39, 39);
pub const CARD: Color = Color::Rgb(54, 54, 54);
pub const HOVER: Color = Color::Rgb(70, 70, 70);
pub const SELECTED: Color = Color::Rgb(31, 62, 79);
pub const TEXT: Color = Color::Rgb(242, 242, 242);
pub const DIM: Color = Color::Rgb(170, 170, 170);
pub const FAINT: Color = Color::Rgb(120, 120, 120);
pub const ACCENT: Color = Color::Rgb(96, 205, 255);
pub const GOOD: Color = Color::Rgb(108, 203, 95);
pub const WARN: Color = Color::Rgb(252, 215, 90);
pub const BAD: Color = Color::Rgb(255, 153, 164);

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub type Act = Rc<dyn Fn(&mut App)>;
pub type Wheel = Rc<dyn Fn(&mut App, isize)>;

pub fn act(run: impl Fn(&mut App) + 'static) -> Act {
    Rc::new(run)
}

/// Something that the user can do now: a key, a button, a line of the help.
#[derive(Clone)]
pub struct Command {
    /// The first one is shown.
    pub keys: Vec<KeyEvent>,
    pub label: String,
    pub run: Act,
}

impl Command {
    pub fn new(keys: &[&str], label: impl Into<String>, run: impl Fn(&mut App) + 'static) -> Self {
        Self { keys: keys.iter().map(|k| key(k)).collect(), label: label.into(), run: act(run) }
    }

    pub fn key_name(&self) -> String {
        self.keys.first().map(key_name).unwrap_or_default()
    }
}

/// `x`, `X`, `^x` for Ctrl, or the name of a special key.
fn key(name: &str) -> KeyEvent {
    let code = match name {
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "Space" => KeyCode::Char(' '),
        "Bksp" => KeyCode::Backspace,
        "Del" => KeyCode::Delete,
        "Ins" => KeyCode::Insert,
        "End" => KeyCode::End,
        _ if name.len() > 1 && name.starts_with('^') => {
            return KeyEvent::new(KeyCode::Char(name.as_bytes()[1].into()), KeyModifiers::CONTROL);
        }
        _ => match name.strip_prefix('F').and_then(|n| n.parse().ok()) {
            Some(number) => KeyCode::F(number),
            None => KeyCode::Char(name.chars().next().expect("a key has a name")),
        },
    };
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn key_name(key: &KeyEvent) -> String {
    match key.code {
        KeyCode::Char(' ') => "Space".into(),
        KeyCode::Char(c) if key.modifiers.contains(KeyModifiers::CONTROL) => format!("Ctrl+{}", c.to_uppercase()),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Backspace => "Bksp".into(),
        KeyCode::Delete => "Del".into(),
        KeyCode::Insert => "Ins".into(),
        code => code.to_string(),
    }
}

/// An area that answers to the mouse.
pub struct Hit {
    pub area: Rect,
    pub click: Act,
    pub double: Option<Act>,
    /// For the right button.
    pub menu: Option<Act>,
}

pub struct Ui<'a, 'b> {
    pub frame: &'a mut Frame<'b>,
    /// `None` while something else is in front.
    pub mouse: Option<Position>,
    /// Grows with time, for what moves.
    pub clock: usize,
    pub hits: Vec<Hit>,
    pub wheels: Vec<(Rect, Wheel)>,
}

impl Ui<'_, '_> {
    pub fn is_over(&self, area: Rect) -> bool {
        self.mouse.is_some_and(|m| area.contains(m))
    }

    pub fn fill(&mut self, area: Rect, color: Color) {
        self.frame.buffer_mut().set_style(area, Style::new().bg(color));
    }

    /// One line, cut where the area ends. Texts of other systems lose what could control the terminal.
    pub fn put(&mut self, area: Rect, line: impl Into<Line<'static>>) {
        let area = area.intersection(self.frame.area());
        if area.is_empty() {
            return;
        }
        let mut line: Line = line.into();
        for span in &mut line.spans {
            if span.content.contains(|c: char| c.is_control() || c.width() == Some(0)) {
                span.content = visible(&span.content).replace(['\n', '\t'], " ").into();
            }
        }
        let long = line.width() > area.width.into();
        self.frame.buffer_mut().set_line(area.x, area.y, &line, area.width);
        if long {
            self.frame.buffer_mut()[(area.right() - 1, area.y)].set_symbol("…");
        }
    }

    pub fn hit(&mut self, area: Rect, click: Act) {
        self.hits.push(Hit { area, click, double: None, menu: None });
    }

    pub fn wheel(&mut self, area: Rect, turn: impl Fn(&mut App, isize) + 'static) {
        self.wheels.push((area, Rc::new(turn)));
    }

    pub fn spinner(&self) -> &'static str {
        SPINNER[self.clock % SPINNER.len()]
    }

    /// Draws a button, and gives its width.
    pub fn button(&mut self, x: u16, y: u16, command: &Command, primary: bool) -> u16 {
        let area = Rect::new(x, y, button_width(command), 1);
        let over = self.is_over(area);
        let (back, front, hint) = match (primary, over) {
            (true, false) => (ACCENT, Color::Black, Color::Rgb(0, 70, 100)),
            (true, true) => (Color::Rgb(150, 224, 255), Color::Black, Color::Rgb(0, 70, 100)),
            (false, false) => (CARD, TEXT, ACCENT),
            (false, true) => (HOVER, TEXT, ACCENT),
        };
        let mut spans = vec![Span::raw(" "), Span::styled(command.label.clone(), Style::new().fg(front))];
        if !command.keys.is_empty() {
            spans.push(Span::raw(" "));
            spans.push(Span::styled(command.key_name(), Style::new().fg(hint)));
        }
        self.put(area, spans);
        self.fill(area, back);
        self.hit(area, command.run.clone());
        area.width
    }

    /// Hides what is behind, for the eyes and for the mouse, and gives the inside of a box in the middle.
    pub fn modal(&mut self, title: &str, width: u16, height: u16, outside: Act) -> Rect {
        let screen = self.frame.area();
        self.frame.buffer_mut().set_style(screen, Style::new().fg(FAINT).bg(Color::Rgb(22, 22, 22)));
        (self.hits, self.wheels) = (Vec::new(), Vec::new());
        self.hit(screen, outside);
        let area = screen.centered(
            ratatui::layout::Constraint::Length((width + 4).min(screen.width)),
            ratatui::layout::Constraint::Length((height + 4).min(screen.height)),
        );
        self.frame.render_widget(Clear, area);
        let title = Line::from(format!(" {} ", visible(title).replace('\n', " "))).bold().fg(TEXT);
        let block = Block::bordered().border_type(BorderType::Rounded).border_style(FAINT).bg(LAYER).fg(TEXT);
        self.frame.render_widget(block.title(title), area);
        // Clicks between the controls do nothing.
        self.hit(area, act(|_| {}));
        area.inner(ratatui::layout::Margin::new(2, 2))
    }

    pub fn scrollbar(&mut self, area: Rect, first: usize, count: usize) {
        let height = usize::from(area.height);
        if count > height && !area.is_empty() {
            let mut state = ScrollbarState::new(count - height + 1).viewport_content_length(height).position(first);
            let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(None)
                .thumb_symbol("▐")
                .thumb_style(FAINT);
            self.frame.render_stateful_widget(bar, area, &mut state);
        }
    }

    /// A field where the user types.
    pub fn input(&mut self, area: Rect, input: &TextArea<'static>, focused: bool) {
        self.fill(area, if focused { Color::Rgb(24, 24, 24) } else { CARD });
        let inner = Rect { x: area.x + 1, width: area.width.saturating_sub(2), ..area };
        let mut shown = input.clone();
        shown.set_cursor_style(if focused { Style::new().reversed() } else { Style::new() });
        self.frame.render_widget(&shown, inner);
    }
}

pub fn button_width(command: &Command) -> u16 {
    let key = if command.keys.is_empty() { 0 } else { command.key_name().width() + 1 };
    (command.label.width() + key + 2) as u16
}

/// An empty field of one or more lines.
pub fn text_area(text: &str, placeholder: &str) -> TextArea<'static> {
    let mut area = TextArea::new(text.lines().map(String::from).collect());
    area.set_cursor_line_style(Style::new());
    area.set_style(Style::new().fg(TEXT));
    area.set_placeholder_text(placeholder);
    area.set_placeholder_style(Style::new().fg(FAINT));
    area.set_selection_style(Style::new().bg(SELECTED));
    area.move_cursor(ratatui_textarea::CursorMove::Bottom);
    area.move_cursor(ratatui_textarea::CursorMove::End);
    area
}

/// The place in a list, and the first line that is visible.
#[derive(Default)]
pub struct Cursor {
    pub at: usize,
    first: Cell<usize>,
}

impl Cursor {
    pub fn new(at: usize) -> Self {
        Self { at, ..Default::default() }
    }

    pub fn step(&mut self, by: isize, count: usize) {
        self.at = self.at.saturating_add_signed(by).min(count.saturating_sub(1));
    }

    /// The lines to draw, so that the chosen one is among them.
    pub fn window(&self, height: u16, count: usize) -> Range<usize> {
        self.window_at(self.at, height, count)
    }

    /// Like [`Cursor::window`], for a chosen line that is known in another way.
    pub fn window_at(&self, at: usize, height: u16, count: usize) -> Range<usize> {
        let height = usize::from(height);
        let at = at.min(count.saturating_sub(1));
        let first = self.first.get().min(at).max((at + 1).saturating_sub(height)).min(count.saturating_sub(height));
        self.first.set(first);
        first..(first + height).min(count)
    }
}

/// How far the keys that move go, if this is one of them.
pub fn movement(key: &KeyEvent, page: isize) -> Option<isize> {
    match key.code {
        KeyCode::Up => Some(-1),
        KeyCode::Down => Some(1),
        KeyCode::PageUp => Some(-page),
        KeyCode::PageDown => Some(page),
        KeyCode::Home => Some(isize::MIN / 2),
        KeyCode::End => Some(isize::MAX / 2),
        _ => None,
    }
}

/// Lines and buttons one under the other, that scroll together.
pub struct Flow {
    area: Rect,
    first: usize,
    count: usize,
}

impl Flow {
    pub fn new(area: Rect, scroll: &Cell<usize>) -> Self {
        // One column for the scrollbar.
        Self { area: Rect { width: area.width.saturating_sub(1), ..area }, first: scroll.get(), count: 0 }
    }

    /// The place of the next line, if it is visible.
    pub fn next(&mut self) -> Option<Rect> {
        let row = self.count.checked_sub(self.first).filter(|r| *r < self.area.height.into());
        self.count += 1;
        row.map(|r| Rect { y: self.area.y + r as u16, height: 1, ..self.area })
    }

    pub fn line(&mut self, ui: &mut Ui, line: impl Into<Line<'static>>) {
        if let Some(area) = self.next() {
            ui.put(area, line);
        }
    }

    pub fn text(&mut self, ui: &mut Ui, text: &str, color: Color) {
        for line in wrap(text, self.area.width.into()) {
            self.line(ui, line.fg(color));
        }
    }

    /// A small title and its value.
    pub fn field(&mut self, ui: &mut Ui, label: &str, value: &str) {
        if !value.trim().is_empty() {
            self.line(ui, "");
            self.line(ui, label.to_string().fg(FAINT));
            self.text(ui, value, TEXT);
        }
    }

    pub fn buttons(&mut self, ui: &mut Ui, commands: &[Command]) {
        let mut x = 0;
        let mut area = self.next();
        for (i, command) in commands.iter().enumerate() {
            let width = button_width(command);
            if x > 0 && x + width > self.area.width {
                // An empty line, or the buttons of two lines would touch.
                self.next();
                (x, area) = (0, self.next());
            }
            if let Some(area) = area {
                ui.button(area.x + x, area.y, command, i == 0);
            }
            x += width + 1;
        }
    }

    /// Keeps the scroll within what was drawn.
    pub fn end(self, ui: &mut Ui, scroll: &Cell<usize>) {
        let last = self.count.saturating_sub(self.area.height.into());
        if scroll.get() > last {
            scroll.set(last);
        }
        ui.scrollbar(Rect { width: self.area.width + 1, ..self.area }, self.first.min(last), self.count);
    }
}

pub fn scroll(cell: &Cell<usize>, by: isize) {
    cell.set(cell.get().saturating_add_signed(by));
}

/// Breaks at spaces, and inside the words that are longer than a line.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for line in visible(text).replace('\t', "    ").lines() {
        let (mut current, mut used) = (String::new(), 0);
        for word in line.split_inclusive(' ') {
            if used > 0 && used + word.trim_end().width() > width {
                lines.push(std::mem::take(&mut current));
                used = 0;
            }
            for c in word.chars() {
                let wide = c.width().unwrap_or(0);
                if used + wide > width && used > 0 {
                    if c == ' ' {
                        continue;
                    }
                    lines.push(std::mem::take(&mut current));
                    used = 0;
                }
                current.push(c);
                used += wide;
            }
        }
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_spaces_and_inside_long_words() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefgh ij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a\n\nb\u{202e}", 9), ["a", "", "b\u{fffd}"]);
    }

    #[test]
    fn keeps_the_chosen_line_visible() {
        let mut cursor = Cursor::default();
        assert_eq!(cursor.window(3, 10), 0..3);
        cursor.step(4, 10);
        assert_eq!(cursor.window(3, 10), 2..5);
        cursor.step(-1, 10);
        assert_eq!(cursor.window(3, 10), 2..5);
        cursor.step(isize::MAX / 2, 10);
        assert_eq!((cursor.at, cursor.window(3, 10)), (9, 7..10));
        // The list has become shorter.
        assert_eq!(cursor.window(3, 2), 0..2);
    }
}
