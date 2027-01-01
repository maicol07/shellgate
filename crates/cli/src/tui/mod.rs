//! The interface in the terminal, for the mouse and for the keyboard.
//!
//! Screens draw from an [`App`] that they cannot change, and leave behind the areas that answer to the mouse. Keys and
//! clicks run the same [`Command`]s. What is slow runs in a thread, and ends in the main one.

mod categories;
mod cleanup;
mod details;
mod dialog;
mod files;
mod home;
mod identities;
mod log;
mod many;
mod ports;
mod project;
mod settings;
mod ui;
mod usage;

use std::{
    any::Any,
    collections::{BTreeSet, HashMap},
    error::Error,
    io::Write,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    process::{Command as Process, Stdio},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{
            self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode,
            KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
        },
        execute,
    },
    layout::{Margin, Position, Rect},
    style::{Style, Stylize},
    text::Span,
};
use shellgate_core::{
    AskError, Catalog, Conflict, Item, Outcome, Reply, Script, Settings, Side, Workspace, cancel_refreshes,
    distributions, is_signing_in, refresh, remote_url, sync,
};
use unicode_width::UnicodeWidthStr;

use dialog::{Dialog, Row};
use ui::{ACCENT, Act, BAD, BASE, CARD, Command, DIM, FAINT, GOOD, Hit, LAYER, TEXT, Ui, WARN, Wheel, act, wrap};

/// While something moves on the screen, and while nothing does.
const BUSY: Duration = Duration::from_millis(80);
const IDLE: Duration = Duration::from_millis(250);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const NOTICE: Duration = Duration::from_secs(5);
const CLIPBOARD: &str = if cfg!(windows) { "clip.exe" } else { "/usr/bin/pbcopy" };
/// Each refresh may start a program that gives credentials, so it is not more frequent.
const REFRESH: Duration = Duration::from_secs(300);
/// A command that fails sooner has probably shown a message that nobody has read.
const TOO_SOON: Duration = Duration::from_secs(5);
/// What `ssh` answers when the connection does not work or ends.
const SSH_FAILED: i32 = 255;

type Done = Box<dyn FnOnce(&mut App, Box<dyn Any + Send>)>;
type Outside = Box<dyn FnOnce(&mut App)>;

/// Something slow that is running.
struct Task {
    id: usize,
    label: String,
    done: Done,
}

enum Message {
    /// `Err` is a panic.
    Done(usize, thread::Result<Box<dyn Any + Send>>),
    /// One of the systems of a run of [`many`].
    Reply { run: usize, index: usize, reply: Result<Reply, AskError> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Connections,
    Files,
    Many,
    Cleanup,
    Settings,
    Log,
}

const PAGES: [(Page, &str, &str); 5] = [
    (Page::Connections, "1", "Connections"),
    (Page::Files, "2", "Files"),
    (Page::Many, "3", "Several systems"),
    (Page::Cleanup, "4", "Clean up"),
    (Page::Settings, "5", "Settings"),
];

struct Notice {
    text: String,
    /// Errors stay until the user does something else.
    until: Option<Instant>,
}

/// A question to answer before a synchronization can end.
struct Question {
    vault: PathBuf,
    conflict: Conflict,
    side: Side,
}

pub struct App {
    workspace: Workspace,
    settings: Settings,
    catalog: Option<Arc<Catalog>>,
    items: Vec<Item>,
    scripts: Vec<Script>,
    /// Addresses of the repositories of the workspace.
    remotes: Vec<String>,
    /// The connections that AI agents may see, by id.
    agents: BTreeSet<String>,
    /// The WSL distributions of this PC.
    distributions: Vec<String>,
    page: Page,
    home: home::Home,
    files: files::Browser,
    many: many::Many,
    cleanup: cleanup::Cleanup,
    config: settings::Config,
    log: Option<log::LogView>,
    project: Option<project::ProjectView>,
    ports: ports::Ports,
    check: Option<details::Diagnosis>,
    usage: Option<usage::Usage>,
    /// The sources asked since the program started, with their last errors.
    asked: HashMap<String, Option<String>>,
    questions: Vec<Question>,
    dialogs: Vec<Dialog>,
    notice: Option<Notice>,
    tasks: Vec<Task>,
    later: Vec<(Instant, Act)>,
    /// What needs the whole terminal.
    outside: Option<Outside>,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
    /// Gives numbers to tasks, forms and runs.
    count: usize,
    hits: Vec<Hit>,
    wheels: Vec<(Rect, Wheel)>,
    mouse: Option<Position>,
    last_click: Option<(Instant, Position)>,
    started: Instant,
    broken: bool,
    quit: bool,
}

pub fn run(workspace: Workspace) -> Result<(), Box<dyn Error>> {
    let mut app = App::new(workspace)?;
    let mut terminal = ratatui::try_init()?;
    let result = enter().map_err(Into::into).and_then(|()| {
        app.start();
        app.run(&mut terminal)
    });
    app.files.close();
    let _ = leave();
    ratatui::try_restore()?;
    result
}

fn enter() -> std::io::Result<()> {
    execute!(std::io::stdout(), EnableMouseCapture, EnableBracketedPaste)
}

fn leave() -> std::io::Result<()> {
    execute!(std::io::stdout(), DisableBracketedPaste, DisableMouseCapture)
}

impl App {
    fn new(workspace: Workspace) -> Result<Self, Box<dyn Error>> {
        let (sender, receiver) = channel();
        Ok(Self {
            workspace,
            settings: Settings::load()?,
            catalog: None,
            items: Vec::new(),
            scripts: Vec::new(),
            remotes: Vec::new(),
            agents: BTreeSet::new(),
            distributions: Vec::new(),
            page: Page::Connections,
            home: home::Home::default(),
            files: files::Browser::default(),
            many: many::Many::default(),
            cleanup: cleanup::Cleanup::default(),
            config: settings::Config::default(),
            log: None,
            project: None,
            ports: ports::Ports::default(),
            check: None,
            usage: None,
            asked: HashMap::new(),
            questions: Vec::new(),
            dialogs: Vec::new(),
            notice: None,
            tasks: Vec::new(),
            later: Vec::new(),
            outside: None,
            sender,
            receiver,
            count: 0,
            hits: Vec::new(),
            wheels: Vec::new(),
            mouse: None,
            last_click: None,
            started: Instant::now(),
            broken: false,
            quit: false,
        })
    }

    fn start(&mut self) {
        self.reload();
        self.sync();
        self.work("Looking for WSL", distributions, |app, found| app.distributions = found);
        self.after(REFRESH, App::refresh_known);
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<(), Box<dyn Error>> {
        while !self.quit {
            if let Some(outside) = self.outside.take() {
                leave()?;
                ratatui::try_restore()?;
                outside(self);
                *terminal = ratatui::try_init()?;
                enter()?;
                // What was typed while the other program was closing is not for here.
                while event::poll(Duration::ZERO)? {
                    event::read()?;
                }
            }
            terminal.draw(|frame| self.draw(frame))?;
            let is_moving = !self.tasks.is_empty() || self.log.is_some() || self.many.is_running();
            if event::poll(if is_moving { BUSY } else { IDLE })? {
                // All of them, or a mouse that moves would fall behind.
                while event::poll(Duration::ZERO)? {
                    self.handle(event::read()?);
                    if self.outside.is_some() {
                        break;
                    }
                }
            }
            self.tick();
            if self.broken {
                return Err("an operation in the background ended in an unexpected way".into());
            }
        }
        Ok(())
    }

    fn tick(&mut self) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                Message::Done(id, Ok(value)) => {
                    if let Some(at) = self.tasks.iter().position(|t| t.id == id) {
                        (self.tasks.remove(at).done)(self, value);
                    }
                }
                Message::Done(_, Err(_)) => self.broken = true,
                Message::Reply { run, index, reply } => self.many.receive(run, index, reply),
            }
        }
        let now = Instant::now();
        let ready: Vec<Act> = self.later.extract_if(.., |(when, _)| *when <= now).map(|(_, act)| act).collect();
        ready.iter().for_each(|act| act(self));
        self.notice.take_if(|n| n.until.is_some_and(|until| until < now));
        if let Some(log) = &mut self.log {
            log.read();
        }
        self.watch_tunnels();
        self.watch_edits();
        self.read_usage();
    }

    // What the screens use.

    /// Runs something slow in a thread, then `done` with what it gave.
    fn work<T: Send + 'static>(
        &mut self,
        label: impl Into<String>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut App, T) + 'static,
    ) {
        self.count += 1;
        let (id, sender) = (self.count, self.sender.clone());
        let done: Done = Box::new(|app, value| done(app, *value.downcast().expect("a task gives what it promised")));
        self.tasks.push(Task { id, label: label.into(), done });
        thread::spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| Box::new(work()) as Box<dyn Any + Send>));
            // Nobody listens after the program ends.
            let _ = sender.send(Message::Done(id, result));
        });
    }

    fn after(&mut self, wait: Duration, run: impl Fn(&mut App) + 'static) {
        self.later.push((Instant::now() + wait, act(run)));
    }

    fn say(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), until: Some(Instant::now() + NOTICE) });
    }

    fn fail(&mut self, error: impl ToString) {
        self.notice = Some(Notice { text: sentence(&error.to_string()), until: None });
    }

    /// Opens a page of the browser.
    fn browse(&mut self, page: &str) {
        if let Err(error) = Process::new(crate::BROWSER).arg(page).spawn() {
            self.fail(error);
        }
    }

    fn copy(&mut self, text: &str) {
        let copied =
            Process::new(CLIPBOARD).env("LC_CTYPE", "UTF-8").stdin(Stdio::piped()).spawn().and_then(|mut clip| {
                clip.stdin.take().expect("stdin is piped").write_all(text.as_bytes())?;
                clip.wait()
            });
        match copied {
            Ok(_) => self.say(format!("Copied: {text}")),
            Err(error) => self.fail(error),
        }
    }

    /// Runs `shellgate` with these arguments in this terminal, then comes back.
    fn run_outside(&mut self, arguments: Vec<String>) {
        self.outside = Some(Box::new(move |app| {
            let started = Instant::now();
            let status = std::env::current_exe()
                .and_then(|cli| Process::new(cli).args(app.workspace.args()).args(&arguments).status());
            match status {
                Err(error) => app.fail(error),
                Ok(status) if status.success() => {}
                Ok(status) => {
                    if status.code() == Some(SSH_FAILED) || started.elapsed() < TOO_SOON {
                        println!("\nPress Enter to go back to Shellgate.");
                        let _ = std::io::stdin().read_line(&mut String::new());
                    }
                }
            }
            // It may have changed what was used last.
            app.reload();
        }));
    }

    fn reload(&mut self) {
        // An error here comes again below, where it is shown.
        if self.workspace.needs_vault().unwrap_or(false) {
            (self.items, self.scripts, self.catalog) = (Vec::new(), Vec::new(), None);
            self.home.searching_ends();
            return self.choose_vault();
        }
        let workspace = self.workspace.clone();
        let load = move || {
            let workspace = match &workspace.only {
                Some(_) => workspace,
                None => Workspace::choose(None, Some(&workspace.name)).map_err(|e| e.to_string())?,
            };
            let remotes = workspace.vaults.iter().filter_map(|v| remote_url(v)).collect();
            let catalog = Catalog::load(&workspace).map_err(|e| e.to_string())?;
            let items = catalog.items();
            let agents = catalog.agent_connections(&items).map_err(|e| e.to_string())?;
            Ok::<_, String>((items, catalog.scripts(), remotes, agents, catalog))
        };
        let name = self.workspace.name.clone();
        self.work("Reading the vault", load, move |app, loaded| {
            if app.workspace.name != name {
                return;
            }
            match loaded {
                Ok((items, scripts, remotes, agents, catalog)) => {
                    (app.remotes, app.agents) = (remotes, agents);
                    app.workspace = catalog.workspace().clone();
                    (app.items, app.scripts, app.catalog) = (items, scripts, Some(Arc::new(catalog)));
                    app.home_loaded();
                    app.load_project();
                }
                Err(error) => {
                    // Never show the connections of another workspace.
                    (app.items, app.scripts, app.catalog) = (Vec::new(), Vec::new(), None);
                    // There is nothing to search, and the keys of the other pages must work.
                    app.home.searching_ends();
                    app.fail(error);
                }
            }
        });
    }

    fn can_sync(&self) -> bool {
        self.workspace.only.is_none() && !self.workspace.vaults.is_empty()
    }

    fn is_working(&self, label: &str) -> bool {
        self.tasks.iter().any(|t| t.label == label)
    }

    /// Sends and receives the changes of all the vaults, with the answers given so far.
    fn sync(&mut self) {
        const LABEL: &str = "Synchronizing";
        if !self.can_sync() || self.is_working(LABEL) {
            return;
        }
        let vaults = self.workspace.vaults.clone();
        let answers: Vec<_> = self.questions.drain(..).map(|q| (q.vault, (q.conflict, q.side))).collect();
        let work = move || {
            let (mut questions, mut errors, mut received) = (Vec::new(), Vec::new(), false);
            for vault in vaults {
                let choices: Vec<_> = answers.iter().filter(|(v, _)| *v == vault).map(|(_, c)| c.clone()).collect();
                match sync(&vault, &choices) {
                    Ok(Outcome::Synced { received: r, .. }) => received |= r,
                    Ok(Outcome::Conflicts(conflicts)) => {
                        let question = |conflict| Question { vault: vault.clone(), conflict, side: Side::Local };
                        questions.extend(conflicts.into_iter().map(question));
                    }
                    Err(error) => errors.push(error.to_string()),
                }
            }
            (questions, errors, received)
        };
        self.work(LABEL, work, |app, (questions, errors, received)| {
            app.questions = questions;
            if !errors.is_empty() {
                app.fail(errors.join("\n"));
            }
            if !app.questions.is_empty() {
                app.show_conflicts();
            }
            if received {
                app.reload();
            }
        });
    }

    fn show_conflicts(&mut self) {
        self.menu("Different changes to the same entry", |app| {
            let mut rows = Vec::new();
            for (i, question) in app.questions.iter().enumerate() {
                let conflict = &question.conflict;
                rows.push(Row::note(format!("{}, {}", conflict.name, conflict.field), ""));
                for (side, name, value) in
                    [(Side::Local, "This PC", &conflict.local), (Side::Remote, "Remote", &conflict.remote)]
                {
                    let value = match Conflict::shown(value.as_ref()) {
                        None => "(encrypted)".into(),
                        Some(text) if text.is_empty() => "(empty)".into(),
                        Some(text) => text,
                    };
                    let choose = move |app: &mut App| {
                        if let Some(question) = app.questions.get_mut(i) {
                            question.side = side;
                        }
                    };
                    rows.push(Row::new(name, value, choose).chosen(question.side == side).stays());
                }
            }
            rows.push(Row::note("", ""));
            rows.push(Row::new("Apply", "keeps the marked values", App::sync).marked("✓", GOOD));
            rows
        });
    }

    /// Runs a change of the vault, then shows and sends it.
    fn change<T: Send + 'static, E: ToString>(
        &mut self,
        label: &str,
        work: impl FnOnce(&Catalog) -> Result<T, E> + Send + 'static,
        done: impl FnOnce(&mut App, T) + 'static,
    ) {
        let Some(catalog) = self.catalog.clone() else { return };
        self.work(
            label,
            move || work(&catalog).map_err(|e| e.to_string()),
            |app, result| match result {
                Ok(value) => {
                    app.changed();
                    done(app, value);
                }
                Err(error) => app.fail(error),
            },
        );
    }

    /// Like [`App::change`], for a form that closes only if it works.
    fn submit_change<T: Send + 'static, E: ToString>(
        &mut self,
        form: &dialog::Form,
        work: impl FnOnce(&Catalog) -> Result<T, E> + Send + 'static,
    ) {
        let Some(catalog) = self.catalog.clone() else { return };
        let work = move || work(&catalog).map_err(|e| sentence(&e.to_string()));
        self.submit(form, work, |app, _| app.changed());
    }

    fn changed(&mut self) {
        self.reload();
        self.sync();
    }

    fn refresh(&mut self, sources: Vec<String>) {
        let Some(catalog) = self.catalog.clone() else { return };
        if sources.is_empty() {
            return self.say("Nothing to refresh: AWS, Kubernetes and Docker are the ones that change");
        }
        for source in sources {
            let label = format!("Refreshing {}", catalog.name(&source));
            if self.is_working(&label) {
                continue;
            }
            let (catalog, asked) = (catalog.clone(), source.clone());
            let work = move || refresh(&catalog, &asked).err().map(|e| e.to_string());
            self.work(label, work, move |app, error| {
                if let Some(error) = &error {
                    let name = app.catalog.as_ref().map(|c| c.name(&source)).unwrap_or_default();
                    app.fail(format!("{name}: {error}"));
                }
                app.asked.insert(source, error);
                // One reading of the vault is enough for sources that end together.
                if !app.tasks.iter().any(|t| t.label.starts_with("Refreshing ")) {
                    app.reload();
                }
            });
        }
    }

    /// Keeps up to date what the user has already refreshed: the rest may ask for an approval, and nobody would know why.
    fn refresh_known(&mut self) {
        let known: Vec<String> = self.asked.iter().filter(|(_, e)| e.is_none()).map(|(id, _)| id.clone()).collect();
        if !known.is_empty() && self.settings.auto_refresh {
            self.refresh(known);
        }
        self.after(REFRESH, App::refresh_known);
    }

    // Input.

    fn handle(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(plain(key)),
            Event::Mouse(mouse) => self.click(mouse),
            Event::Paste(text) => self.paste(&text),
            _ => {}
        }
    }

    fn key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return self.ask_quit();
        }
        if !self.dialogs.is_empty() {
            return self.dialog_key(key);
        }
        // An error has been read.
        self.notice.take_if(|n| n.until.is_none());
        let is_done = match self.page {
            Page::Connections => self.home_key(key),
            Page::Files => self.files_key(key),
            Page::Many => self.many_key(key),
            Page::Cleanup => self.cleanup_key(key),
            Page::Settings => self.settings_key(key),
            Page::Log => self.log_key(key),
        };
        if is_done {
            return;
        }
        // Capital letters come with Shift or without it.
        let key = KeyEvent::new(key.code, key.modifiers & KeyModifiers::CONTROL);
        let known = self.commands().into_iter().chain(self.global_commands());
        if let Some(command) = known.into_iter().find(|c| c.keys.contains(&key)) {
            (command.run)(self);
        }
    }

    fn paste(&mut self, text: &str) {
        if !self.dialogs.is_empty() {
            return self.dialog_paste(text);
        }
        let line = text.lines().next().unwrap_or_default();
        if let Some(input) = self.page_input() {
            input.insert_str(line);
        }
    }

    /// The field of the page where the user is typing.
    fn page_input(&mut self) -> Option<&mut ratatui_textarea::TextArea<'static>> {
        match self.page {
            Page::Connections => self.home.input(),
            Page::Many => self.many.input(),
            Page::Log => self.log.as_mut().and_then(log::LogView::input),
            _ => None,
        }
    }

    fn click(&mut self, event: MouseEvent) {
        let place = Position::new(event.column, event.row);
        self.mouse = Some(place);
        let by = match event.kind {
            MouseEventKind::ScrollUp => -3,
            MouseEventKind::ScrollDown => 3,
            _ => 0,
        };
        if by != 0 {
            if let Some((_, turn)) = self.wheels.iter().rev().find(|(area, _)| area.contains(place)) {
                turn.clone()(self, by);
            }
            return;
        }
        let MouseEventKind::Down(button) = event.kind else { return };
        // What is drawn last is in front.
        let Some(hit) = self.hits.iter().rev().find(|h| h.area.contains(place)) else { return };
        let is_double = self.last_click.is_some_and(|(when, at)| at == place && when.elapsed() < DOUBLE_CLICK);
        let run = match button {
            MouseButton::Right => hit.menu.clone(),
            MouseButton::Left if is_double && hit.double.is_some() => hit.double.clone(),
            MouseButton::Left => Some(hit.click.clone()),
            MouseButton::Middle => None,
        };
        self.last_click = (button == MouseButton::Left && !is_double).then(|| (Instant::now(), place));
        if let Some(run) = run {
            self.notice.take_if(|n| n.until.is_none());
            run(self);
        }
    }

    fn go(&mut self, page: Page) {
        self.page = page;
        match page {
            Page::Files => self.show_files(),
            Page::Cleanup => self.search_stale(),
            _ => {}
        }
    }

    fn commands(&self) -> Vec<Command> {
        match self.page {
            Page::Connections => self.home_commands(),
            Page::Files => self.files_commands(),
            Page::Many => self.many_commands(),
            Page::Cleanup => self.cleanup_commands(),
            Page::Settings => self.settings_commands(),
            Page::Log => self.log_commands(),
        }
    }

    fn global_commands(&self) -> Vec<Command> {
        let mut all: Vec<Command> =
            PAGES.iter().map(|(page, key, name)| Command::new(&[key], *name, |app| app.go(*page))).collect();
        if self.can_sync() {
            all.push(Command::new(&["S"], "Sync", App::sync));
        }
        all.push(Command::new(&["I"], "Identities", App::show_identities));
        if self.is_refreshing() {
            all.push(Command::new(&["K"], "Stop refreshing", |_| cancel_refreshes()));
        }
        if !self.questions.is_empty() {
            all.push(Command::new(&["!"], "Conflicts", App::show_conflicts));
        }
        all.push(Command::new(&["?", "F1"], "Help", App::show_help));
        all.push(Command::new(&["q"], "Quit", App::ask_quit));
        all
    }

    fn is_refreshing(&self) -> bool {
        self.tasks.iter().any(|t| t.label.starts_with("Refreshing "))
    }

    fn show_help(&mut self) {
        // The keys of the list, not those of the search.
        self.home.searching_ends();
        let list = |commands: Vec<Command>| {
            let row = |c: &Command| Row::note(format!("{:>7}", c.key_name()), c.label.clone());
            commands.iter().filter(|c| !c.keys.is_empty()).map(row).collect::<Vec<_>>()
        };
        let mut rows = list(self.commands());
        rows.extend([Row::note("", ""), Row::note("Everywhere", "")]);
        rows.extend(list(self.global_commands()));
        rows.extend([Row::note("", ""), Row::note("Mouse", "")]);
        for (gesture, effect) in [
            ("  Click", "Choose a line, press a button"),
            ("  Twice", "Open"),
            ("  Right", "Everything that can be done with a line"),
            ("  Wheel", "Scroll"),
            ("  Shift", "Hold it to select text as in any terminal"),
        ] {
            rows.push(Row::note(gesture, effect));
        }
        self.menu("Keys", move |_| rows.clone());
    }

    /// Asks only when something would stop.
    fn ask_quit(&mut self) {
        let mut open = Vec::new();
        match self.ports.count() {
            0 => {}
            1 => open.push("One open port closes.".to_string()),
            n => open.push(format!("{n} open ports close.")),
        }
        open.extend(self.files.unfinished());
        if open.is_empty() {
            self.quit = true;
            return;
        }
        self.dialogs.clear();
        self.ask("Quit Shellgate?", &open.join("\n"), "Quit", |app| app.quit = true);
    }

    // Drawing.

    fn draw(&mut self, frame: &mut ratatui::Frame) {
        let clock = (self.started.elapsed().as_millis() / BUSY.as_millis()) as usize;
        let mouse = self.mouse.filter(|_| self.dialogs.is_empty());
        let mut ui = Ui { frame, mouse, clock, hits: Vec::new(), wheels: Vec::new() };
        let screen = ui.frame.area();
        ui.fill(screen, BASE);
        ui.frame.buffer_mut().set_style(screen, Style::new().fg(TEXT));
        let notice = self.notice_lines(screen.width);
        let footer = 1 + notice.len() as u16;
        let body = Rect { y: 2, height: screen.height.saturating_sub(3 + footer), ..screen }.inner(Margin::new(1, 0));
        self.draw_header(&mut ui, Rect { height: 1, ..screen });
        if self.catalog.is_none() && self.page != Page::Settings {
            let text = if self.tasks.is_empty() {
                "The vault could not be read. Press 5 for the settings, where a vault can be added."
            } else {
                "Reading the vault…"
            };
            ui.put(Rect { x: body.x + 1, height: 1, ..body }, text.fg(DIM));
        } else {
            match self.page {
                Page::Connections => self.draw_home(&mut ui, body),
                Page::Files => self.draw_files(&mut ui, body),
                Page::Many => self.draw_many(&mut ui, body),
                Page::Cleanup => self.draw_cleanup(&mut ui, body),
                Page::Settings => self.draw_settings(&mut ui, body),
                Page::Log => self.draw_log(&mut ui, body),
            }
        }
        for (line, y) in notice.into_iter().zip(screen.bottom().saturating_sub(footer)..) {
            let area = Rect { y, height: 1, ..screen };
            ui.put(Rect { x: 1, width: screen.width.saturating_sub(2), ..area }, line);
            ui.fill(area, CARD);
            ui.hit(area, act(|app| app.notice = None));
        }
        self.draw_footer(&mut ui, Rect { y: screen.bottom().saturating_sub(1), height: 1, ..screen });
        let last = self.dialogs.len();
        for (i, dialog) in self.dialogs.iter().enumerate() {
            ui.mouse = self.mouse.filter(|_| i + 1 == last);
            self.draw_dialog(dialog, &mut ui);
        }
        (self.hits, self.wheels) = (ui.hits, ui.wheels);
    }

    fn notice_lines(&self, width: u16) -> Vec<Span<'static>> {
        let Some(notice) = &self.notice else { return Vec::new() };
        let (mark, color) = if notice.until.is_some() { ("✓", GOOD) } else { ("✗", BAD) };
        let mut lines = wrap(&notice.text, usize::from(width).saturating_sub(5));
        lines.truncate(4);
        lines
            .into_iter()
            .enumerate()
            .map(|(i, l)| format!("{} {l}", if i == 0 { mark } else { " " }).fg(color))
            .collect()
    }

    fn draw_header(&self, ui: &mut Ui, area: Rect) {
        ui.fill(area, LAYER);
        let mut x = area.x + 1;
        ui.put(Rect { x, width: 11, ..area }, "◆ Shellgate".fg(ACCENT).bold());
        x += 13;
        // On a narrow terminal, only the numbers of the pages where the user is not.
        let full: usize = PAGES.iter().map(|(_, _, name)| name.len() + 5).sum();
        let is_wide = usize::from(area.width) > full + 25;
        for (page, key, name) in PAGES {
            let is_here = page == self.page || page == Page::Connections && self.page == Page::Log;
            let text = if is_wide || is_here { format!(" {key} {name} ") } else { format!(" {key} ") };
            let place = Rect { x, width: text.width() as u16, ..area };
            let style = match (is_here, ui.is_over(place)) {
                (true, _) => Style::new().fg(TEXT).bg(BASE).bold(),
                (false, true) => Style::new().fg(TEXT).bg(CARD),
                (false, false) => Style::new().fg(DIM),
            };
            ui.put(place, Span::styled(text, style));
            ui.hit(place, act(move |app| app.go(page)));
            x += place.width + 1;
        }
        let mut right = area.right();
        let mut chip = |ui: &mut Ui, text: String, color, run: Act| {
            let width = text.width() as u16 + 2;
            if right < x + width {
                return;
            }
            right -= width;
            let place = Rect { x: right, width, ..area };
            ui.put(place, format!(" {text} ").fg(color));
            if ui.is_over(place) {
                ui.fill(place, CARD);
            }
            ui.hit(place, run);
        };
        chip(ui, format!("{} ▾", self.workspace.name), TEXT, act(App::choose_workspace));
        if !self.questions.is_empty() {
            chip(ui, format!("⚠ {}", self.questions.len()), WARN, act(App::show_conflicts));
        }
        if self.ports.count() > 0 {
            chip(ui, format!("⇄ {}", self.ports.count()), GOOD, act(App::show_tunnels));
        }
        if self.is_refreshing() && is_signing_in() {
            let text = format!("{} Sign in to AWS in the browser  ✕", ui.spinner());
            chip(ui, text, WARN, act(|_| cancel_refreshes()));
        } else if let Some(task) = self.tasks.last() {
            chip(ui, format!("{} {}", ui.spinner(), task.label), FAINT, act(|_| {}));
        }
    }

    fn draw_footer(&self, ui: &mut Ui, area: Rect) {
        ui.fill(area, LAYER);
        let (help, quit) = if self.is_searching() { ("F1", "^c") } else { ("?", "q") };
        let fixed = [Command::new(&[help], "Help", App::show_help), Command::new(&[quit], "Quit", App::ask_quit)];
        let hint = |c: &Command| (c.key_name().width() + c.label.width() + 3) as u16;
        let end = area.right().saturating_sub(fixed.iter().map(hint).sum());
        let mut draw = |x: u16, command: &Command| {
            let place = Rect { x, width: hint(command) - 1, ..area };
            let label = format!(" {}", command.label);
            ui.put(place, vec![Span::raw(" "), command.key_name().fg(ACCENT), label.fg(DIM)]);
            if ui.is_over(place) {
                ui.fill(place, CARD);
            }
            ui.hit(place, command.run.clone());
        };
        let mut x = area.x;
        for command in self.commands().iter().filter(|c| !c.keys.is_empty()) {
            if x + hint(command) > end {
                break;
            }
            draw(x, command);
            x += hint(command);
        }
        let mut x = end;
        for command in &fixed {
            draw(x, command);
            x += hint(command);
        }
    }
}

/// With AltGr, Windows says that Ctrl and Alt are down: what matters is the character.
fn plain(mut key: KeyEvent) -> KeyEvent {
    if matches!(key.code, KeyCode::Char(_)) && key.modifiers.contains(KeyModifiers::CONTROL | KeyModifiers::ALT) {
        key.modifiers -= KeyModifiers::CONTROL | KeyModifiers::ALT;
    }
    key
}

/// The messages of the core start in lower case.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

pub fn ago(time: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    match now.saturating_sub(time) {
        0..60 => "just now".into(),
        seconds @ 60..3600 => format!("{} min ago", seconds / 60),
        seconds @ 3600..86_400 => format!("{} h ago", seconds / 3600),
        86_400..172_800 => "yesterday".into(),
        seconds => format!("{} days ago", seconds / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};
    use shellgate_core::{Item, Kind};

    use super::*;

    fn app() -> App {
        let dir = tempfile::tempdir().unwrap();
        for (name, content) in [("vaultversion", "24.0"), ("vaultkey", "id\nc2FsdHNhbHQ=\n")] {
            std::fs::write(dir.path().join(name), content).unwrap();
        }
        for name in ["categories", "stores"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        let workspace = Workspace { only: Some(dir.path().into()), ..Default::default() };
        let mut app = App::new(workspace.clone()).unwrap();
        app.catalog = Some(Arc::new(Catalog::load(&workspace).unwrap()));
        app.items = ["Box", "a very long name, 漢字, that does not fit in a narrow terminal"]
            .map(|name| Item {
                id: name.into(),
                name: name.into(),
                kind: Kind::Server,
                group: "Default".into(),
                detail: "u@h".into(),
                path: vec![name.into()],
                place: Vec::new(),
                role: None,
                public_ip: None,
                site: None,
                tags: vec!["prod".into()],
                notes: Some("one\ntwo".into()),
                last_used: Some(1),
                production: true,
                editable: true,
                state: None,
                source: None,
                actions: Vec::new(),
                logs: true,
                files: true,
                blocked: None,
            })
            .into();
        app.home.loaded(&app.items);
        app
    }

    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let cells = terminal.backend().buffer().content();
        let rows = cells.chunks(width.into()).map(|row| row.iter().map(|c| c.symbol()).collect::<String>());
        rows.collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn every_page_fits_any_terminal() {
        for page in ['1', '3', '4', '5'] {
            for dialog in ["", "?", "a", "n", "I"] {
                let mut app = app();
                app.key(KeyEvent::from(KeyCode::Tab));
                for key in [page].into_iter().chain(dialog.chars()) {
                    app.key(KeyEvent::from(KeyCode::Char(key)));
                }
                for (width, height) in [(1, 1), (3, 40), (12, 4), (40, 10), (80, 24), (250, 70)] {
                    screen(&mut app, width, height);
                }
            }
        }
    }

    #[test]
    fn the_search_has_the_focus_at_the_start() {
        let mut app = app();
        for key in "bo".chars() {
            app.key(KeyEvent::from(KeyCode::Char(key)));
        }
        let text = screen(&mut app, 120, 30);
        assert!(text.contains("Go to the list") && !text.contains("漢"), "{text}");
        app.key(KeyEvent::from(KeyCode::Enter));
        assert_eq!(app.chosen_item().map(|i| i.name.as_str()), Some("Box"));
        app.key(KeyEvent::from(KeyCode::Char('5')));
        assert!(screen(&mut app, 120, 30).contains("Settings of this PC"));
    }

    #[test]
    fn the_vault_can_be_managed() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let key = "0b9ce9c5-6fd1-4c4b-9e1c-0d6a4e3f1a11\nAAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
        write(".git/HEAD", "");
        write("vaultversion", "25.4");
        write("vaultkey", key);
        // Under "All connections" of XPipe.
        let category = r#"{"name": "Empty", "parentUuid": "bfb0b51a-e7a3-4ce4-8878-8d4cb5828d6c"}"#;
        write("categories/empty/category.json", category);
        write("stores/web/entry.json", r#"{"name": "web", "categoryUuid": "empty"}"#);
        write("stores/web/store.json", r#"{"type": "ssh", "host": "h", "port": 22}"#);
        write("stores/site/entry.json", r#"{"name": "Site", "categoryUuid": "empty"}"#);
        let service = r#"{"type": "customService", "host": "web", "remotePort": 81, "serviceProtocolType": null}"#;
        write("stores/site/store.json", service);
        let workspace = Workspace { vaults: vec![dir.path().into()], ..Default::default() };
        let open = |keys: &[KeyCode]| {
            let mut app = App::new(workspace.clone()).unwrap();
            app.catalog = Some(Arc::new(Catalog::load(&workspace).unwrap()));
            app.items = app.catalog.as_ref().unwrap().items();
            app.home_loaded();
            app.key(KeyEvent::from(KeyCode::Tab));
            for key in keys {
                app.key(KeyEvent::from(*key));
            }
            for (width, height) in [(1, 1), (30, 9), (80, 24)] {
                screen(&mut app, width, height);
            }
            screen(&mut app, 120, 50)
        };
        let key = KeyCode::Char;
        let shows = |keys: &[KeyCode], texts: &[&str]| {
            let shown = open(keys);
            texts.iter().for_each(|t| assert!(shown.contains(t), "{t} is not in\n{shown}"));
        };
        shows(&[key('I')], &["The vault has no identities.", "New identity…"]);
        shows(&[key('I'), KeyCode::Enter], &["New identity", "SSH key", "User"]);
        shows(&[KeyCode::Up], &["Edit category", "Delete category"]);
        shows(&[KeyCode::Up, key('e')], &["Edit category", "Inside", "Default identity"]);
        shows(&[KeyCode::Up, key('N')], &["New category", "Inside", "Empty"]);
        shows(&[key('e')], &["Category", "Empty"]);
        shows(&[key('p'), KeyCode::Down, KeyCode::Enter], &["Site, port 81", "New service…"]);
        shows(&[key('p'), KeyCode::Down, KeyCode::Enter, KeyCode::Enter], &["Edit service", "Protocol", "Path"]);
        shows(&[key('i')], &["From a file…"]);
    }

    #[test]
    fn a_click_does_what_the_key_does() {
        let mut app = app();
        let text = screen(&mut app, 120, 30);
        let header = text.lines().next().unwrap();
        let x = header[..header.find("5 Settings").unwrap()].chars().count() as u16;
        let kind = MouseEventKind::Down(MouseButton::Left);
        app.click(MouseEvent { kind, column: x + 2, row: 0, modifiers: KeyModifiers::NONE });
        assert!(screen(&mut app, 120, 30).contains("Settings of this PC"));
        app.key(KeyEvent::from(KeyCode::Char('1')));
        let text = screen(&mut app, 120, 30);
        assert!(text.contains("Box"), "{text}");
    }
}
