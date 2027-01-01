//! The connections as a tree: its lines, its keyboard, its marks and how it unfolds.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    rc::Rc,
    time::{Duration, Instant},
};

use crate::ui::{
    Button, CheckBox, FontIcon, LIST, ListGroup, ScrollViewHandle, icons::glyphs, scroll_handle,
    visual_state::KeySpline,
};
use gpui::{
    AccessibleAction, AnyElement, App, Bounds, Canvas, ContentMask, Context, Div, FocusHandle, Hitbox, HitboxBehavior,
    Hsla, IntoElement, KeyDownEvent, Modifiers, MouseButton, MouseMoveEvent, ParentElement, PathBuilder, Pixels, Role,
    SharedString, Stateful, Styled, Window, canvas, div, fill, point, prelude::*, px, size,
};
use shellgate_core::{Branch, Item, Kind};

use crate::{
    hub::Hub,
    live,
    motion::{Fade, ease_out},
    tabs::Part,
    text,
    widgets::{Colors, logo, picture, production, tag, tile, total, two_lines},
};

const ROW: f32 = LIST.row;
const INDENT: f32 = 24.0;
const HEADER: f32 = LIST.header;
/// How an `Expander` slides its content, from `expander.rs` of the library.
const EXPAND: (Duration, KeySpline) = (Duration::from_millis(333), KeySpline { p1: (0.0, 0.0), p2: (0.0, 1.0) });
const COLLAPSE: (Duration, KeySpline) = (Duration::from_millis(167), KeySpline { p1: (1.0, 1.0), p2: (0.0, 1.0) });
const UNFOLD: Duration = Duration::from_millis(200);
/// The height of the bar of the selected line.
const BAR: f32 = 16.0;
const SLIDE: Duration = Duration::from_millis(350);
/// How long the lines take to reach their place when the filter changes, and from how far at most.
const REARRANGE: Duration = Duration::from_millis(300);
const FAR: f32 = 3.0 * ROW;
/// Lines further than this from the window are only a space.
const NEAR: f32 = 400.0;

pub struct Tree {
    focus: FocusHandle,
    /// The line that the keyboard is on.
    cursor: Option<String>,
    /// Whether it must be scrolled into view.
    reveal: Rc<Cell<bool>>,
    /// What the user opened and closed, by filter and id.
    changed: HashMap<String, bool>,
    /// What is opening or closing, since the first picture of it.
    moving: HashMap<String, Cell<Option<Instant>>>,
    /// The connections the user chose, to do the same thing to all of them.
    pub marked: BTreeSet<String>,
    /// Where a range of marks starts.
    anchor: Option<String>,
    /// The lines of the last picture, for the keyboard.
    lines: Rc<RefCell<Vec<Line>>>,
    /// Where the first line was in the window.
    top: Rc<Cell<f32>>,
    bar: Rc<RefCell<Option<Bar>>>,
    /// The lines that are not at rest, by id.
    lights: Rc<RefCell<HashMap<String, Light>>>,
    rearranged: Option<Rearranged>,
    pub scroll: ScrollViewHandle,
}

/// Where the lines were before the filter changed, by id.
struct Rearranged {
    from: HashMap<String, f32>,
    /// The first picture of the new filter.
    since: Cell<Option<Instant>>,
}

/// How far a line is drawn from its place, and how visible it is: the new ones appear, the others slide.
fn on_the_way(from: Option<f32>, to: f32, t: f32) -> (f32, f32) {
    match from {
        Some(from) => ((from - to).clamp(-FAR, FAR) * (1.0 - ease_out(t)), 1.0),
        None => (0.0, ease_out(t)),
    }
}

/// What the mouse and the selection make appear on a line.
#[derive(Default)]
struct Light {
    back: Fade,
    check: Fade,
}

/// The bar of the selected line, which goes from one to the next.
struct Bar {
    filter: String,
    id: String,
    /// Where it was drawn, from the top of the tree.
    y: f32,
    /// Where it comes from, if another line had it.
    from: Option<f32>,
    since: Instant,
}

/// The top and the bottom of the bar: one end leaves first and the other follows.
fn slide(from: Option<f32>, to: f32, t: f32) -> (f32, f32) {
    let (top, bottom) = from.map_or((to + BAR / 2.0, to + BAR / 2.0), |y| (y, y + BAR));
    let (first, last) = (ease_out((t * 2.0).min(1.0)), ease_out((t * 1.5 - 0.5).max(0.0)));
    let (up, down) = match from {
        Some(from) if from < to => (last, first),
        Some(_) => (first, last),
        None => (first, first),
    };
    (top + (to - top) * up, bottom + (to + BAR - bottom) * down)
}

#[derive(Clone)]
pub struct Line {
    id: String,
    /// What to remember about it, if it can be folded.
    pub fold: Option<(String, bool)>,
    parent: Option<String>,
    pub item: Option<Item>,
    /// Its place, from the top of the tree.
    y: f32,
}

impl Line {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// A connection shown outside the tree.
    pub fn of(item: Item) -> Self {
        Self { id: item.id.clone(), fold: None, parent: None, item: Some(item), y: 0.0 }
    }
}

/// Systems shown together, in a frame with their category.
pub struct Group<'a> {
    pub id: String,
    pub name: SharedString,
    pub count: usize,
    pub systems: Vec<Branch<'a>>,
}

/// Each category that has systems of its own, with the names of those above it.
pub fn groups(branches: Vec<Branch>) -> Vec<Group> {
    fn collect<'a>(branches: Vec<Branch<'a>>, above: &str, out: &mut Vec<Group<'a>>) {
        for branch in branches {
            let name = match (branch.spot.name.as_str(), above) {
                ("", _) => tr!("No group").to_string(),
                (name, "") => name.into(),
                (name, above) => format!("{above} › {name}"),
            };
            let (categories, systems): (Vec<_>, Vec<_>) =
                branch.children.into_iter().partition(|b| b.spot.kind.is_none());
            if !systems.is_empty() {
                let count = branch.count - categories.iter().map(|c| c.count).sum::<usize>();
                out.push(Group { id: branch.spot.id, name: name.clone().into(), count, systems });
            }
            collect(categories, &name, out);
        }
    }
    let mut out = Vec::new();
    collect(branches, "", &mut out);
    out
}

impl Tree {
    pub fn new(cx: &mut Context<Hub>) -> Self {
        Self {
            focus: cx.focus_handle(),
            cursor: None,
            reveal: Rc::default(),
            changed: HashMap::new(),
            moving: HashMap::new(),
            marked: BTreeSet::new(),
            anchor: None,
            lines: Rc::default(),
            top: Rc::default(),
            bar: Rc::default(),
            lights: Rc::default(),
            rearranged: None,
            scroll: ScrollViewHandle::new(),
        }
    }

    /// The lines go from where they are now to where the next filter puts them.
    pub fn rearrange(&mut self) {
        let from = self.lines.borrow().iter().map(|l| (l.id.clone(), l.y)).collect();
        self.rearranged = Some(Rearranged { from, since: Cell::default() });
    }

    /// The marks of what is still there.
    pub fn keep(&mut self, is_there: impl Fn(&str) -> bool) {
        self.marked.retain(|id| is_there(id));
    }

    pub fn set(&mut self, key: String, open: bool) {
        self.moving.insert(key.clone(), Cell::default());
        self.changed.insert(key, open);
    }

    fn mark(&mut self, id: &str) {
        if !self.marked.remove(id) {
            self.marked.insert(id.into());
        }
        self.anchor = Some(id.into());
    }

    /// Marks everything between the last mark and this line.
    fn mark_until(&mut self, id: &str) {
        let anchor = self.anchor.clone().or_else(|| self.cursor.clone()).unwrap_or_else(|| id.into());
        let lines = self.lines.borrow();
        let at = |id: &str| lines.iter().position(|l| l.id == id);
        if let (Some(a), Some(b)) = (at(&anchor), at(id)) {
            let between = lines[a.min(b)..=a.max(b)].iter().filter(|l| l.item.is_some());
            self.marked.extend(between.map(|l| l.id.clone()));
        }
    }
}

/// What the lines being drawn have in common.
struct Drawing<'a> {
    hub: &'a Hub,
    /// Before the ids, to remember how each filter was left.
    filter: String,
    is_open: bool,
    colors: Colors,
    cursor_shown: bool,
    height: f32,
    y: f32,
    /// How far the group being drawn is from its place.
    group_shift: f32,
    lines: Vec<Line>,
    /// Whether something is still moving.
    moving: bool,
    still: bool,
}

impl Drawing<'_> {
    /// Whether it is open, and how much of it is shown.
    fn fold(&mut self, id: &str, is_open: bool) -> (String, bool, f32) {
        let (key, open, t) = self.progress(id, is_open, |_| UNFOLD);
        let shown = ease_out(t);
        (key, open, if open { shown } else { 1.0 - shown })
    }

    /// Whether it is open, and how far it is in opening or closing.
    fn progress(&mut self, id: &str, is_open: bool, time: impl Fn(bool) -> Duration) -> (String, bool, f32) {
        let key = format!("{}{id}", self.filter);
        let tree = &self.hub.tree;
        let open = tree.changed.get(&key).copied().unwrap_or(is_open);
        let since = tree.moving.get(&key).filter(|_| !self.still);
        let t = since.map_or(1.0, |since| {
            let start = since.get().unwrap_or_else(Instant::now);
            since.set(Some(start));
            start.elapsed().as_secs_f32() / time(open).as_secs_f32()
        });
        self.moving |= t < 1.0;
        (key, open, t.min(1.0))
    }

    /// How far what comes next is drawn from its place, and how visible it is.
    fn rearranging(&mut self, id: &str) -> (f32, f32) {
        let Some(rearranged) = self.hub.tree.rearranged.as_ref().filter(|_| !self.still) else { return (0.0, 1.0) };
        let start = rearranged.since.get().unwrap_or_else(Instant::now);
        rearranged.since.set(Some(start));
        let t = start.elapsed().as_secs_f32() / REARRANGE.as_secs_f32();
        self.moving |= t < 1.0;
        on_the_way(rearranged.from.get(id).copied(), self.y, t.min(1.0))
    }

    fn is_near(&self) -> bool {
        let y = self.hub.tree.top.get() + self.y;
        (-NEAR..self.height + NEAR).contains(&y)
    }

    /// The lines below another one, as much as is shown of them.
    fn below(
        &mut self,
        branches: Vec<Branch>,
        parent: &str,
        depth: usize,
        shown: f32,
        cx: &mut Context<Hub>,
    ) -> (Option<Div>, f32) {
        if shown == 0.0 {
            return (None, 0.0);
        }
        let start = self.y;
        let rows: Vec<AnyElement> =
            branches.into_iter().map(|b| self.branch(b, parent, depth, cx).into_any_element()).collect();
        let height = (self.y - start) * shown;
        self.y = start + height;
        let inside = div().w_full().flex().flex_col().children(rows);
        // It comes out from under the line above, but a long one must not fly by.
        let hidden = (height / shown).min(2.0 * ROW) * (shown - 1.0);
        let inside = if shown < 1.0 { inside.absolute().top(px(hidden)).left_0() } else { inside };
        let clip = div().relative().w_full().flex_none().h(px(height)).opacity(shown).child(inside);
        (Some(if shown < 1.0 { clip.overflow_hidden() } else { clip }), height)
    }

    fn branch(&mut self, branch: Branch, parent: &str, depth: usize, cx: &mut Context<Hub>) -> Div {
        let holds = text::holds(branch.spot.role, branch.containers(), branch.count);
        let Branch { spot, item, children, .. } = branch;
        let (key, open, shown) = self.fold(&spot.id, self.is_open);
        let fold = (!children.is_empty()).then_some((key, open));
        let line = Line { id: spot.id.clone(), fold, parent: Some(parent.into()), item: item.cloned(), y: self.y };
        let row = match self.is_near() {
            true => {
                let (shift, opacity) = self.rearranging(&spot.id);
                let row = self.row(&line, &spot.name, spot.kind.unwrap_or(Kind::Other), holds, depth, shown, cx);
                // The group it is in already moves.
                row.top(px(shift - self.group_shift)).opacity(opacity).into_any_element()
            }
            false => div().h(px(ROW)).into_any_element(),
        };
        self.lines.push(line);
        self.y += ROW;
        let (below, _) = self.below(children, &spot.id, depth + 1, shown, cx);
        div().w_full().flex().flex_col().child(row).children(below)
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        line: &Line,
        name: &str,
        kind: Kind,
        holds: String,
        depth: usize,
        shown: f32,
        cx: &mut Context<Hub>,
    ) -> Stateful<Div> {
        let (tree, colors) = (&self.hub.tree, self.colors);
        let is_marked = tree.marked.contains(&line.id);
        let is_selected = is_marked || self.hub.selected.as_ref() == Some(&line.id);
        let has_cursor = self.cursor_shown && tree.cursor.as_ref() == Some(&line.id);
        let check_shown = self.check_shown(&line.id);
        let check = line.item.as_ref().filter(|_| LIST.has_checks).map(|item| {
            let (hub, id) = (cx.entity(), line.id.clone());
            let check = CheckBox::new(SharedString::from(format!("mark/{id}")))
                // The library makes room for a label, which would cover the rest of the line.
                .w(px(20.0))
                .min_w(px(20.0))
                .checked(is_marked)
                .accessibility_label(tr!("Select %{name}", name = item.name))
                .on_change(move |_, _, cx| {
                    hub.update(cx, |hub, cx| {
                        hub.tree.mark(&id);
                        cx.notify();
                    })
                });
            // A click on it is not one on the line.
            div().id("mark").on_click(|_, _, cx| cx.stop_propagation()).opacity(check_shown).child(check)
        });
        let arrow = line.fold.as_ref().map(|(key, open)| {
            let (key, open) = (key.clone(), *open);
            div()
                .id("arrow")
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .hover(|s| s.bg(colors.hover))
                .child(chevron(shown, colors.secondary))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |hub, _, _, cx| {
                    cx.stop_propagation();
                    hub.tree.set(key.clone(), !open);
                    cx.notify();
                }))
        });
        let mut row = div()
            .id(SharedString::from(line.id.clone()))
            .role(Role::TreeItem)
            .aria_label(SharedString::from(name.to_string()))
            .aria_level(depth + 1)
            .aria_selected(is_selected)
            .group("line")
            .relative()
            .w_full()
            .flex_none()
            .h(px(ROW))
            .px(px(4.0))
            .child(self.light(&line.id, is_selected, check_shown).left(px(4.0)).right(px(4.0)))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    // Clear of the bar of the selected line.
                    .pl(px(12.0 + INDENT * depth as f32))
                    .pr(px(8.0))
                    .rounded(px(4.0))
                    .when(has_cursor, |d| d.border_1().border_color(colors.primary))
                    .when(LIST.has_checks, |d| d.child(div().w(px(20.0)).h(px(32.0)).flex_none().children(check)))
                    .child(div().size(px(24.0)).flex_none().children(arrow))
                    .children(self.content(line, name, kind, holds, is_selected, cx)),
            )
            .when(LIST.has_bar && is_selected && !is_marked, |d| d.child(self.bar(&line.id)));
        if has_cursor && tree.reveal.get() {
            row = row.child(self.reveal());
        }
        if let Some((key, open)) = &line.fold {
            let (hub, key) = (cx.entity(), key.clone());
            let set = move |open: bool, cx: &mut App| {
                hub.update(cx, |hub, cx| {
                    hub.tree.set(key.clone(), open);
                    cx.notify();
                })
            };
            let close = set.clone();
            row = row
                .aria_expanded(*open)
                .on_a11y_action(AccessibleAction::Expand, move |_, _, cx| set(true, cx))
                .on_a11y_action(AccessibleAction::Collapse, move |_, _, cx| close(false, cx));
        }
        let item = line.item.clone();
        let open_tab = cx.listener(move |hub, event: &gpui::ClickEvent, _, cx| {
            if let Some(item) = item.as_ref().filter(|_| event.is_middle_click()) {
                hub.open_tab(item, Part::Overview, cx);
            }
        });
        let (line, menu) = (line.clone(), line.clone());
        let row = row
            .on_click(cx.listener(move |hub, event: &gpui::ClickEvent, window, cx| {
                hub.click(&line, event.click_count(), event.modifiers(), window, cx);
            }))
            .on_aux_click(open_tab);
        self.hub.with_menu(row, menu, cx)
    }

    /// `holds` says what the line contains, under its name.
    fn content(
        &self,
        line: &Line,
        name: &str,
        kind: Kind,
        holds: String,
        is_selected: bool,
        cx: &mut Context<Hub>,
    ) -> Vec<AnyElement> {
        let (icons, colors) = (&self.hub.icons, self.colors);
        let Some(item) = &line.item else {
            let icon = tile(kind, LIST.icon, colors);
            let name = two_lines(name.to_string(), holds, colors).flex_1();
            return vec![icon.into_any_element(), name.into_any_element()];
        };
        let summary = item.summary();
        let detail = match (item.role, summary.is_empty()) {
            // Its path says nothing more than the lines above.
            (Some(_), true) => holds,
            (Some(_), false) => format!("{holds} · {summary}"),
            (None, is_empty) => {
                let detail = if is_empty { item.path.join(" › ") } else { summary };
                if holds.is_empty() { detail } else { format!("{detail} · {holds}") }
            }
        };
        let mut out = vec![
            picture(icons, item, LIST.icon, colors),
            two_lines(item.name.clone(), detail, colors).flex_1().into_any_element(),
        ];
        out.extend(live::state(item, colors).map(IntoElement::into_any_element));
        out.extend(item.production.then(|| production(colors).into_any_element()));
        out.extend(item.tags.iter().map(|t| tag(t, colors).into_any_element()));
        let actions = div()
            .id("actions")
            .flex_none()
            .flex()
            .items_center()
            .when(LIST.hides_actions && !is_selected, |d| d.opacity(0.0).group_hover("line", |s| s.opacity(1.0)))
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(item.blocked.is_none().then(|| self.hub.terminal_icons(item, cx)))
            .children(self.hub.part_icons(item, cx).into_iter().map(|icon| icon.tab_stop(false)));
        out.push(actions.into_any_element());
        out
    }

    fn check_shown(&self, id: &str) -> f32 {
        self.hub.tree.lights.borrow().get(id).map_or(0.0, |l| l.check.value(Instant::now()))
    }

    /// The background of the line it is in, when it is selected or under the mouse.
    /// It also decides how much of the check box the next picture shows.
    fn light(&self, id: &str, is_selected: bool, check_shown: f32) -> Canvas<Hitbox> {
        let (lights, id, color, still) = (
            self.hub.tree.lights.clone(),
            id.to_string(),
            if is_selected { (LIST.selected)(self.colors) } else { self.colors.hover },
            self.still,
        );
        let has_marks = !self.hub.tree.marked.is_empty();
        let paint = move |place: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window, _: &mut App| {
            // Windows tells when the mouse leaves the window, but not with a move.
            let is_over = move |window: &Window| window.is_window_hovered() && hitbox.is_hovered(window);
            let (is_hovered, now) = (is_over(window), Instant::now());
            let target = |is_shown: bool| if is_shown { 1.0 } else { 0.0 };
            let (back, check) =
                (target(is_selected || (is_hovered && LIST.has_hover)), target(has_marks || is_hovered));
            let view = window.current_view();
            // Compared with what was painted: a scroll also changes the line under the mouse.
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                if phase.capture() && is_over(window) != is_hovered {
                    cx.notify(view);
                }
            });
            let mut lights = lights.borrow_mut();
            let light = lights.entry(id.clone()).or_default();
            light.back.aim(back, still, now);
            light.check.aim(check, still, now);
            let shown = light.back.value(now);
            if shown > 0.0 {
                window.paint_quad(fill(place, color.opacity(shown)).corner_radii(px(4.0)));
            }
            if shown != back || check_shown != check {
                window.request_animation_frame();
            } else if back == 0.0 && check == 0.0 {
                lights.remove(&id);
            }
        };
        canvas(|place, window, _| window.insert_hitbox(place, HitboxBehavior::Normal), paint)
            .absolute()
            .top_0()
            .bottom_0()
    }

    /// Marks the line it is in as selected, coming from the one that was before.
    fn bar(&self, id: &str) -> impl IntoElement + use<> {
        let (tree, color, still) = (&self.hub.tree, self.colors.accent, self.still);
        let (last, top, filter, id) = (tree.bar.clone(), tree.top.clone(), self.filter.clone(), id.to_string());
        let paint = move |place: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
            let y = f32::from(place.top()) - top.get();
            let mut last = last.borrow_mut();
            let (from, since) = match last.take() {
                Some(bar) if bar.id == id => (bar.from, bar.since),
                bar => (bar.filter(|b| b.filter == filter).map(|b| b.y), Instant::now()),
            };
            let t = if still { 1.0 } else { since.elapsed().as_secs_f32() / SLIDE.as_secs_f32() }.min(1.0);
            *last = Some(Bar { filter, id, y, from, since });
            let (start, end) = slide(from, y, t);
            let at = |y: f32, height: f32| {
                let origin = point(place.left(), px(top.get() + y));
                Bounds { origin, size: size(place.size.width, px(height)) }
            };
            // Only on the two lines, not on what is between them.
            for line in from.into_iter().chain([y]) {
                let bounds = at(line - (ROW - BAR) / 2.0, ROW);
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    window.paint_quad(fill(at(start, end - start), color).corner_radii(px(1.5)));
                });
            }
            if t < 1.0 {
                window.request_animation_frame();
            }
        };
        canvas(|_, _, _| {}, paint).absolute().left(px(4.0)).top(px((ROW - BAR) / 2.0)).w(px(3.0)).h(px(BAR))
    }

    /// Scrolls until the line it is in can be seen.
    fn reveal(&self) -> impl IntoElement + use<> {
        let (flag, scroll) = (self.hub.tree.reveal.clone(), scroll_handle(&self.hub.tree.scroll));
        // The bar of the marks covers the bottom.
        let covered = if self.hub.tree.marked.is_empty() { px(0.0) } else { px(96.0) };
        let measure = move |line: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            flag.set(false);
            let (view, mut offset) = (scroll.bounds(), scroll.offset());
            let bottom = view.bottom() - covered;
            if line.top() < view.top() {
                offset.y += view.top() - line.top();
            } else if line.bottom() > bottom {
                offset.y -= line.bottom() - bottom;
            } else {
                return;
            }
            scroll.set_offset(offset);
            window.on_next_frame(|window, _| window.refresh());
        };
        canvas(measure, |_, _, _, _| {}).absolute().inset_0().size_full()
    }
}

impl Hub {
    /// The lines of a tree. With one group without a name, only what is in it.
    pub fn branches(
        &self,
        groups: Vec<Group>,
        filter: &str,
        is_open: bool,
        colors: Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut drawing = Drawing {
            hub: self,
            filter: format!("{filter}/"),
            is_open,
            colors,
            cursor_shown: self.tree.focus.is_focused(window) && window.last_input_was_keyboard(),
            height: f32::from(window.viewport_size().height),
            y: 0.0,
            group_shift: 0.0,
            lines: Vec::new(),
            moving: false,
            still: cx.reduce_motion(),
        };
        let mut out = div().w_full().flex().flex_col().gap(px(8.0));
        for group in groups {
            out = out.child(drawing.group(group, cx));
            drawing.y += 8.0;
        }
        if drawing.moving {
            window.request_animation_frame();
        }
        // With nothing selected, the next bar does not come from the last one.
        let has_bar = |l: &Line| self.selected.as_ref() == Some(&l.id) && !self.tree.marked.contains(&l.id);
        if !drawing.lines.iter().any(has_bar) {
            self.tree.bar.take();
        }
        self.tree.lines.replace(drawing.lines);
        let top = self.tree.top.clone();
        let measure = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let new = f32::from(bounds.top());
            // The lines far from the window were left out for another position.
            if (top.replace(new) - new).abs() > NEAR / 2.0 {
                window.on_next_frame(|window, _| window.refresh());
            }
        };
        div()
            .id("tree")
            .relative()
            .w_full()
            .role(Role::Tree)
            .aria_label(tr!("Connections"))
            .track_focus(&self.tree.focus)
            .tab_index(0)
            .on_key_down(cx.listener(|hub, event: &KeyDownEvent, window, cx| hub.press(event, window, cx)))
            .child(canvas(measure, |_, _, _, _| {}).absolute().top_0().left_0().size_0())
            .child(out)
            .child(self.line_menu(cx))
            .into_any_element()
    }

    fn click(&mut self, line: &Line, count: usize, modifiers: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.tree.focus, cx);
        match &line.item {
            Some(item) if count == 2 => self.open_tab(item, Part::Overview, cx),
            Some(_) if modifiers.shift => self.tree.mark_until(&line.id),
            Some(_) if modifiers.secondary(cx) || !self.tree.marked.is_empty() => self.tree.mark(&line.id),
            Some(_) => {
                self.tree.anchor = Some(line.id.clone());
                self.select(Some(line.id.clone()), cx);
            }
            None => {
                if let Some((key, open)) = &line.fold {
                    self.tree.set(key.clone(), !open);
                }
            }
        }
        self.tree.cursor = Some(line.id.clone());
        cx.notify();
    }

    fn press(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The header of a category has a focus of its own, and opens by itself.
        if !self.tree.focus.is_focused(window) {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                return;
            }
            if matches!(event.keystroke.key.as_str(), "up" | "down" | "left" | "right" | "home" | "end") {
                window.focus(&self.tree.focus, cx);
            }
        }
        let lines = self.tree.lines.borrow().clone();
        let at = self.tree.cursor.as_ref().and_then(|id| lines.iter().position(|l| l.id == *id));
        let line = at.map(|at| lines[at].clone());
        let fold = line.as_ref().and_then(|l| l.fold.clone());
        let key = event.keystroke.key.as_str();
        let next = match (key, at) {
            ("down" | "up" | "home", None) => Some(0),
            ("down", Some(at)) => Some(at + 1),
            ("up", Some(at)) => at.checked_sub(1),
            ("home", _) => Some(0),
            ("end", _) => lines.len().checked_sub(1),
            ("left", _) if fold.as_ref().is_none_or(|(_, open)| !open) => {
                let parent = line.as_ref().and_then(|l| l.parent.as_ref());
                parent.and_then(|p| lines.iter().position(|l| l.id == *p))
            }
            ("left" | "right", _) => {
                let (Some((key, open)), wanted) = (fold, key == "right") else { return };
                if open == wanted { at.map(|at| at + 1) } else { return self.fold_line(key, wanted, cx) }
            }
            ("enter", _) => {
                match (line.and_then(|l| l.item), fold) {
                    (Some(item), _) => self.open_tab(&item, Part::Overview, cx),
                    (None, Some((key, open))) => self.fold_line(key, !open, cx),
                    (None, None) => {}
                }
                return cx.stop_propagation();
            }
            ("space", _) => {
                if let Some(line) = line.filter(|l| l.item.is_some()) {
                    self.tree.mark(&line.id);
                    cx.notify();
                }
                return cx.stop_propagation();
            }
            ("menu" | "contextmenu", _) => return self.open_menu_at(line, window, cx),
            ("f10", _) if event.keystroke.modifiers.shift => return self.open_menu_at(line, window, cx),
            ("a", _) if event.keystroke.modifiers.secondary(cx) => {
                self.mark_all(cx);
                return cx.stop_propagation();
            }
            _ => return,
        };
        cx.stop_propagation();
        let Some(line) = next.and_then(|at| lines.get(at)) else { return };
        self.tree.cursor = Some(line.id.clone());
        self.tree.reveal.set(true);
        if event.keystroke.modifiers.shift {
            self.tree.mark_until(&line.id);
        } else if line.item.is_some() && self.tree.marked.is_empty() {
            self.select(Some(line.id.clone()), cx);
        }
        cx.notify();
    }

    /// Below a line, for who uses the keyboard.
    fn open_menu_at(&mut self, line: Option<Line>, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if let (Some(line), Some(origin)) = (line, self.menu_origin(cx)) {
            let at = origin + point(px(INDENT), px(line.y + ROW));
            self.open_menu(line, at, window, cx);
        }
    }

    fn fold_line(&mut self, key: String, open: bool, cx: &mut Context<Self>) {
        self.tree.set(key, open);
        cx.stop_propagation();
        cx.notify();
    }
}

impl Drawing<'_> {
    fn group(&mut self, group: Group, cx: &mut Context<Hub>) -> Div {
        let colors = self.colors;
        if group.name.is_empty() {
            let (below, _) = self.below(group.systems, &group.id, 0, 1.0, cx);
            return div()
                .w_full()
                .flex()
                .flex_col()
                .when(LIST.has_frame, |d| {
                    d.py(px(4.0)).rounded(px(8.0)).border_1().border_color(colors.stroke).bg(colors.card)
                })
                .children(below);
        }
        let (shift, opacity) = self.rearranging(&group.id);
        self.group_shift = shift;
        let slide = |open: bool| if open { EXPAND } else { COLLAPSE };
        let (key, open, t) = self.progress(&group.id, true, |open| slide(open).0);
        let is_moving = t < 1.0;
        let id = SharedString::from(key.clone());
        let line = Line { id: group.id.clone(), fold: Some((key, open)), parent: None, item: None, y: self.y };
        let menu = line.clone();
        let has_cursor = self.cursor_shown && self.hub.tree.cursor.as_ref() == Some(&line.id);
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .children(self.hub.icons.get(group.id.trim_start_matches("category/")).map(|icon| logo(icon, 24.0)))
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(group.name.clone()))
            .child(total(group.count));
        // Over the header and not in it, where a click would also fold the category.
        let edit = self.hub.editable_category(&group.id).map(|category| {
            let label = SharedString::from(format!("{}: {}", tr!("Edit category"), category.name));
            let button = Button::new(SharedString::from(format!("edit/{}", group.id)))
                .subtle()
                .accessibility_label(label)
                .content(FontIcon::new(glyphs::EDIT).font_size(16.0).into_any_element())
                .on_click(cx.listener(move |hub, _, _, cx| hub.edit_category(&category.id, cx)));
            // To the left of the arrow of the control.
            let place = div().absolute().top_0().right(px(LIST.edge)).h(px(HEADER)).flex().items_center();
            place.child(div().occlude().child(button))
        });
        let (hub, clicked) = (cx.entity(), line.clone());
        let mut lines = ListGroup::new(id).header(header.into_any_element()).label(group.name).open(open).on_toggle(
            move |(), window, cx| {
                hub.update(cx, |hub, cx| hub.click(&clicked, 1, Modifiers::default(), window, cx));
            },
        );
        self.lines.push(line);
        self.y += HEADER;
        let mut height = 0.0;
        // The control slides its content by itself, and needs it until it is closed.
        if open || is_moving {
            let start = self.y;
            self.y += LIST.above;
            let (below, rows) = self.below(group.systems, &group.id, 0, 1.0, cx);
            // Of a long one only what fits in the window slides, or it would fly by.
            let rows = if is_moving { rows.min(self.height) } else { rows };
            let inside = div().w_full().h(px(rows)).when(is_moving, |d| d.overflow_hidden()).children(below);
            lines = lines.content(inside.into_any_element());
            // With the padding and the border of the control.
            height = rows + LIST.around;
            if is_moving {
                let slid = slide(open).1.easing().sample(t);
                height *= if open { slid } else { 1.0 - slid };
            }
            self.y = start + height;
        }
        let cursor = has_cursor.then(|| {
            let frame = div().absolute().top_0().left_0().w_full().h(px(HEADER));
            let frame = frame.rounded(px(4.0)).border_1().border_color(colors.primary);
            frame.when(self.hub.tree.reveal.get(), |d| d.child(self.reveal()))
        });
        // The control takes all its space at once: here what is below follows its edge.
        let space = div().relative().top(px(shift)).opacity(opacity).w_full().flex_none().child(lines);
        let space = space.children(edit).children(cursor);
        let space = self.hub.with_menu(space, menu, cx);
        if is_moving { space.h(px(HEADER + height)).overflow_hidden() } else { space }
    }
}

/// Points right when closed and down when open.
fn chevron(open: f32, color: Hsla) -> impl IntoElement {
    let paint = move |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut App| {
        let (sin, cos) = (open * std::f32::consts::FRAC_PI_2).sin_cos();
        let center = bounds.center();
        let corner = |x: f32, y: f32| point(center.x + px(x * cos - y * sin), center.y + px(x * sin + y * cos));
        let mut path = PathBuilder::stroke(px(1.2));
        path.move_to(corner(-2.0, -4.0));
        path.line_to(corner(2.0, 0.0));
        path.line_to(corner(-2.0, 4.0));
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    canvas(|_, _, _| {}, paint).size_full()
}

#[cfg(test)]
mod tests {
    use shellgate_core::Spot;

    use super::*;

    #[test]
    fn the_bar_stretches_from_a_line_to_the_next() {
        assert_eq!(slide(Some(0.0), 48.0, 0.0), (0.0, 16.0));
        assert_eq!(slide(Some(0.0), 48.0, 1.0), (48.0, 64.0));
        for (from, to) in [(0.0, 48.0), (48.0, 0.0)] {
            let (top, bottom) = slide(Some(from), to, 0.3);
            assert!(top >= 0.0 && bottom <= 64.0 && bottom - top > BAR, "{top} {bottom}");
        }
        assert_eq!(slide(None, 48.0, 0.0), (56.0, 56.0));
        assert_eq!(slide(None, 48.0, 1.0), (48.0, 64.0));
    }

    #[test]
    fn the_lines_go_where_the_new_filter_puts_them() {
        assert_eq!(on_the_way(Some(96.0), 48.0, 0.0), (48.0, 1.0));
        assert_eq!(on_the_way(Some(96.0), 48.0, 1.0), (0.0, 1.0));
        assert_eq!(on_the_way(Some(9000.0), 0.0, 0.0), (FAR, 1.0), "not across the whole list");
        assert_eq!((on_the_way(None, 48.0, 0.0), on_the_way(None, 48.0, 1.0)), ((0.0, 0.0), (0.0, 1.0)));
    }

    #[test]
    fn a_group_counts_only_its_own_systems() {
        let branch = |name: &str, kind, count, children| Branch {
            spot: Spot { id: name.into(), name: name.into(), kind, role: None },
            item: None,
            count,
            children,
        };
        let server = |name| branch(name, Some(Kind::Server), 0, Vec::new());
        let inner = branch("Shop", None, 1, vec![server("b")]);
        let empty = branch("Clients", None, 1, vec![inner]);
        let groups = groups(vec![branch("Work", None, 2, vec![empty, server("a")])]);
        let seen: Vec<_> = groups.iter().map(|g| (g.name.as_ref(), g.count, g.systems.len())).collect();
        assert_eq!(seen, [("Work", 1, 1), ("Work › Clients › Shop", 1, 1)]);
    }
}
