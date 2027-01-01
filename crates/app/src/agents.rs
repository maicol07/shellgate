//! AI agents: which connections they see, what they did, and the window that asks before they change something.

use std::{
    collections::BTreeSet,
    io::{BufRead, Read, Write, stdin, stdout},
    time::Duration,
};

use gpui::{
    AnyElement, App, AppContext, AsyncApp, Bounds, Context, IntoElement, ParentElement, Render, SharedString, Styled,
    TitlebarOptions, WeakEntity, Window, WindowBounds, WindowOptions, div, px, size,
};
use gpui_winui::{Button, ScrollViewer, TitleBar, ToggleSwitch, WinUiRoot, icons::glyphs, paint::hsla};
use shellgate_core::{Approval, Catalog, Item, Permission, Record, Request, Settings, visible};

use crate::{
    hub::{Colors, Hub, now},
    motion::Wheel,
    settings, text,
};

/// A click meant for the window below must not answer.
const PAUSE: Duration = Duration::from_millis(800);
const SETUP: &str = "claude mcp add --scope user shellgate -- shellgate mcp";
const RECORDS: usize = 20;

#[derive(Default)]
pub struct Agents {
    pub allowed: BTreeSet<String>,
    records: Vec<Record>,
}

impl Agents {
    pub fn is_allowed(&self, id: &str) -> bool {
        self.allowed.contains(id)
    }

    pub fn load(catalog: &Catalog, items: &[Item]) -> Result<Self, String> {
        let allowed = catalog.agent_connections(items).map_err(|e| e.to_string())?;
        Ok(Self { allowed, records: catalog.workspace().records(RECORDS).map_err(|e| e.to_string())? })
    }
}

impl Hub {
    pub fn agents_section(&self, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (hub, id) = (cx.entity(), item.id.clone());
        let on = if item.production { tr!("Yes, read-only") } else { tr!("Yes, changes ask you first") };
        ToggleSwitch::new("agents")
            .is_on(self.agents.allowed.contains(&item.id))
            .header(tr!("Visible to AI agents"))
            .on_content(on)
            .off_content(tr!("No"))
            .on_change(move |on, _, cx| hub.update(cx, |hub, cx| hub.allow_agents(std::slice::from_ref(&id), on, cx)))
    }

    pub fn allow_agents(&mut self, ids: &[String], on: bool, cx: &mut Context<Self>) {
        let Some(catalog) = &self.catalog else { return };
        for id in ids {
            match catalog.workspace().allow_agents(id, on) {
                Ok(()) if on => drop(self.agents.allowed.insert(id.clone())),
                Ok(()) => drop(self.agents.allowed.remove(id)),
                Err(error) => self.error = Some(error.to_string().into()),
            }
        }
        cx.notify();
    }

    pub fn agents_settings(&self, colors: Colors, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let copy = self.copy_button("agents-setup", SETUP.into(), cx);
        let count = tr!("Connections enabled: %{count}", count = self.agents.allowed.len());
        let setup = tr!("%{count}. To add Shellgate to Claude Code: %{command}", count = count, command = SETUP);
        let hub = cx.entity();
        let by_default = ToggleSwitch::new("agents-default")
            .is_on(self.settings.active().agents_see_all)
            .accessibility_label(tr!("Visible by default"))
            .on_content(tr!("Yes"))
            .off_content(tr!("No"))
            .on_change(move |on, _, cx| {
                hub.update(cx, |hub, cx| hub.configure(|s| s.active_mut().agents_see_all = on, cx))
            });
        let detail = tr!(
            "For the connections without a choice of their own, also future ones. Those of a team are only enabled one by one."
        );
        let mut cards = vec![
            settings::card(glyphs::ROBOT, tr!("MCP server"), setup, copy, colors),
            settings::card(glyphs::VIEW, tr!("Visible by default"), detail, by_default, colors),
        ];
        let records = self.agents.records.iter().map(|record| {
            let detail = visible(&record.detail).replace('\n', " ");
            let title = format!("{}: {} {detail}", record.connection, record.tool);
            let when = format!("{}, {}", text::ago(now().saturating_sub(record.time)), record.client);
            let outcome = match record.outcome {
                Permission::Free => tr!("Read"),
                Permission::Approved => tr!("Approved"),
                Permission::Refused => tr!("Refused"),
                Permission::Production => tr!("Blocked: production"),
            };
            settings::row(title, when, outcome, colors)
        });
        let records: Vec<_> = records.collect();
        if !records.is_empty() {
            let (title, detail) = (tr!("What they did"), tr!("The last requests, also those that were refused"));
            cards.push(settings::expander("records", glyphs::HISTORY, title, detail, records, colors));
        }
        cards
    }
}

/// The question of `shellgate mcp`, which writes it on the standard input and
/// takes only the digest of the request as a yes.
struct Question {
    approval: Approval,
    ready: bool,
    wheel: Wheel,
}

/// Runs instead of the main window.
pub fn ask() {
    let mut line = String::new();
    let Some(approval) = stdin().lock().read_line(&mut line).ok().and_then(|_| serde_json::from_str(&line).ok()) else {
        return;
    };
    // Whoever asked has gone.
    std::thread::spawn(|| {
        let _ = stdin().lock().read_to_end(&mut Vec::new());
        std::process::exit(0);
    });
    gpui_platform::application().run(|cx: &mut App| {
        crate::prepare(cx);
        #[cfg(target_os = "macos")]
        cx.activate(true);
        let settings = Settings::load().unwrap_or_default();
        rust_i18n::set_locale(settings::locale(settings.language));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(620.0), px(440.0)), cx))),
            window_min_size: Some(size(px(420.0), px(320.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("Shellgate".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let backdrop = settings::backdrop(settings.mica_alt);
        WinUiRoot::open_window(options, backdrop, cx, |window, cx| {
            // Another program is in front: the taskbar tells the user.
            window.activate_window();
            cx.new(|cx| Question::new(approval, cx))
        })
        .detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}

impl Question {
    fn new(approval: Approval, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |question: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor().timer(PAUSE).await;
            let _ = question.update(cx, |question, cx| {
                question.ready = true;
                cx.notify();
            });
        })
        .detach();
        Self { approval, ready: false, wheel: Wheel::default() }
    }

    fn agree(&self, cx: &mut App) {
        let mut output = stdout();
        let _ = writeln!(output, "{}", self.approval.digest()).and_then(|()| output.flush());
        cx.quit();
    }

    /// What it wants, and the button that agrees.
    fn action(&self) -> (SharedString, SharedString) {
        let name = &self.approval.connection;
        match &self.approval.request {
            Request::Run => (tr!("Run a command on “%{name}”?", name = name), tr!("Run")),
            Request::Read => (tr!("Give the agent a file of “%{name}”?", name = name), tr!("Give")),
            Request::Create(_) => (tr!("Create a file on “%{name}”?", name = name), tr!("Create")),
            Request::Replace(_) => (tr!("Replace a file on “%{name}”?", name = name), tr!("Replace")),
            Request::Start => (tr!("Start “%{name}”?", name = name), tr!("Start")),
            Request::Stop => (tr!("Stop “%{name}”?", name = name), tr!("Stop")),
            Request::Restart => (tr!("Restart “%{name}”?", name = name), tr!("Restart")),
            Request::Update => (tr!("Update the image of “%{name}”?", name = name), tr!("Update")),
        }
    }
}

impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Colors::of(cx);
        let approval = &self.approval;
        let (title, yes) = self.action();
        let mut about = visible(&approval.detail);
        if let Request::Create(path) | Request::Replace(path) = &approval.request {
            about = format!("{about}  {}", visible(path));
        }
        let shown = visible(&approval.text);
        let count = shown.lines().count();
        let lines = shown.lines().map(|l| div().min_h(px(18.0)).child(l.to_string())).collect::<Vec<_>>();
        let code = div()
            .flex_1()
            .min_h(px(0.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .font_family("Cascadia Mono")
            .text_size(px(12.0))
            .child(ScrollViewer::new("request").size_full().child(div().p(px(8.0)).children(lines)));
        let agree = Button::new("agree")
            .accent()
            .disabled(!self.ready)
            .content(yes)
            .on_click(cx.listener(|question, _, _, cx| question.agree(cx)));
        let refuse = Button::new("refuse").content(tr!("Refuse")).on_click(|_, _, cx| cx.quit());
        let buttons = div().flex().justify_end().gap(px(8.0)).child(agree).child(refuse);
        let client = SharedString::from(visible(&approval.client));
        let content = div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(24.0))
            .child(div().text_size(px(20.0)).child(SharedString::from(visible(&title))))
            .child(
                div()
                    .text_color(colors.secondary)
                    .child(tr!("Asked by an AI agent that calls itself “%{client}”.", client = client))
                    .child(about),
            )
            .children((count > 1).then(|| tr!("%{count} lines: read them all.", count = count)))
            .child(if shown.is_empty() { div().flex_1() } else { code })
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.critical))
                    .child(tr!("The agent may be repeating what a hostile system told it.")),
            )
            .child(buttons);
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(14.0))
            .text_color(colors.primary)
            .child(self.wheel.layer())
            .child(TitleBar::new("title-bar").title("Shellgate").window_title_bar(cfg!(target_os = "macos")))
            .child(content)
    }
}
