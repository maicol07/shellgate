//! The pages as in the programs of macOS: titles outside the groups, lines instead of cards, few icons.

use gpui::{
    App, Div, FontWeight, IntoElement, ParentElement, Pixels, RenderOnce, Role, SharedString, Stateful, Styled,
    TitlebarOptions, Window, div, prelude::*, px, relative,
};
use gpui_component::ActiveTheme;
use gpui_winui::icons::glyphs;

use super::{appkit::surface, symbols::FontIcon};
use crate::{
    ui::{
        Button, ComboBox, Expander, ListGroup, ListStyle, Panel, Scopes, SelectorBar, SettingsCard, SettingsExpander,
        SettingsGroup, SettingsIcon,
    },
    widgets::Colors,
};

/// The sizes of the system for the text, its details and the titles.
pub const TEXT: Pixels = px(13.0);
pub const MONO: &str = "Menlo";
pub const SMALL: Pixels = px(11.0);
pub const TITLE: Pixels = px(15.0);
/// From the edge of a group to what is in it.
const MARGIN: f32 = 12.0;
/// More kinds than these go in a list, or they would not fit.
const FEW: usize = 5;

/// Whether the settings have a window of their own, and not a page.
pub const SETTINGS_WINDOW: bool = true;
/// Whether the windows can have the stronger tint of Mica.
pub const HAS_MICA: bool = false;

pub const LIST: ListStyle = ListStyle {
    row: 40.0,
    header: 28.0,
    icon: 24.0,
    above: 0.0,
    around: 0.0,
    edge: 4.0,
    has_checks: false,
    has_bar: false,
    has_hover: false,
    hides_actions: true,
    has_frame: false,
    selected: |colors| colors.accent.opacity(0.2),
};

/// Points right when closed and down when open.
fn arrow(is_open: bool, colors: Colors) -> Div {
    let glyph = if is_open { glyphs::CHEVRON_DOWN } else { glyphs::CHEVRON_RIGHT };
    let icon = FontIcon::new(glyph).font_size(10.0);
    div().flex_none().w(px(12.0)).flex().justify_center().text_color(colors.secondary).child(icon)
}

/// What opens and closes something, as a single button.
fn header(label: SharedString, is_open: bool, on_toggle: impl Fn(&mut Window, &mut App) + 'static) -> Stateful<Div> {
    div()
        .id("header")
        .role(Role::Button)
        .aria_label(label)
        .aria_expanded(is_open)
        .tab_index(0)
        .flex()
        .items_center()
        .gap(px(6.0))
        .on_click(move |_, window, cx| on_toggle(window, cx))
}

impl RenderOnce for ListGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (colors, on_toggle) = (Colors::of(cx), self.on_toggle);
        let header = header(self.label, self.open, move |window, cx| on_toggle((), window, cx))
            .h(px(LIST.header))
            .text_size(px(12.0))
            .text_color(colors.secondary)
            .child(arrow(self.open, colors))
            .children(self.header);
        div().id(self.id).w_full().child(header).children(self.content)
    }
}

/// A part of an inspector.
impl RenderOnce for Expander {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (colors, on_change, expanded) = (Colors::of(cx), self.on_expanded_change, self.expanded);
        let header = header(self.header.clone(), expanded, move |window, cx| on_change(!expanded, window, cx))
            .h(px(32.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(div().flex_1().child(self.header))
            .child(arrow(expanded, colors));
        let content = self.content.map(|content| div().pb(px(12.0)).child(content));
        div().id(self.id).w_full().border_t_1().border_color(colors.stroke).child(header).children(content)
    }
}

/// Only when there is a choice to make.
impl RenderOnce for Scopes {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (on_change, selected) = (self.on_change, self.selected);
        let line = div().w_full().flex().justify_center().pb(px(8.0));
        if self.choices.len() <= 2 {
            return div();
        }
        if self.choices.len() > FEW {
            let choices = self.choices.into_iter().map(|scope| format!("{} ({})", scope.label, scope.count));
            let list = ComboBox::new(self.id).items(choices).selected_index(Some(selected));
            return line.child(list.accessibility_label(tr!("Connections")).on_selection_changed(
                move |index, window, cx| {
                    if let Some(index) = index {
                        on_change(index, window, cx);
                    }
                },
            ));
        }
        let parts = self.choices.into_iter().map(|scope| (scope.label, scope.icon)).collect();
        let bar = SelectorBar::new(self.id).parts(parts).selected_index(Some(selected));
        line.child(bar.on_selection_changed(move |index, window, cx| on_change(index, window, cx)))
    }
}

fn title(text: SharedString) -> Div {
    div().pl(px(MARGIN)).pb(px(6.0)).font_weight(FontWeight::SEMIBOLD).child(text)
}

fn group(colors: Colors, content: impl IntoElement) -> Div {
    div().w_full().rounded(px(10.0)).bg(colors.card).child(surface(colors.card, content))
}

impl RenderOnce for Panel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let content = div().p(px(MARGIN)).child(self.content);
        div().w_full().pb(px(8.0)).children(self.title.map(title)).child(group(Colors::of(cx), content))
    }
}

/// What a system is: the name of a thing and its value, on the same line if they fit.
pub fn fact(label: SharedString, value: String, colors: Colors) -> Div {
    let is_long = value.chars().count() > 32 || value.contains('\n');
    let label = div().flex_none().text_color(colors.secondary).child(label);
    let fact = div().flex().gap(px(if is_long { 2.0 } else { 12.0 })).child(label);
    if is_long { fact.flex_col().child(value) } else { fact.justify_between().child(value) }
}

/// The buttons at the end of a form: the one that Enter would press is the last.
pub fn answers(yes: Button, no: Button) -> Div {
    div().flex().justify_end().gap(px(8.0)).px(px(20.0)).py(px(16.0)).children(in_order(yes, no))
}

/// The two answers to a question.
pub fn in_order(yes: Button, no: Button) -> [Button; 2] {
    [no, yes]
}

/// The bar of a window that only asks something: the system draws it.
pub fn titlebar(title: SharedString) -> TitlebarOptions {
    TitlebarOptions { title: Some(title), ..Default::default() }
}

pub fn title_bar(_: SharedString) -> impl IntoElement {
    gpui::Empty
}

impl RenderOnce for SettingsGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Colors::of(cx);
        let cards = self.cards.into_iter().enumerate().map(|(index, card)| {
            let line = (index > 0).then(|| div().mx(px(MARGIN)).h(px(1.0)).bg(colors.stroke));
            div().children(line).child(card)
        });
        let cards = div().flex().flex_col().children(cards);
        div().w_full().pt(px(12.0)).children(self.title.map(title)).child(group(colors, cards))
    }
}

fn about(title: SharedString, detail: SharedString, colors: Colors) -> Div {
    let detail = div().text_size(SMALL).text_color(colors.secondary).child(detail);
    div().flex_1().min_w(px(0.0)).flex().flex_col().line_height(relative(1.35)).child(title).child(detail)
}

/// A setting inside another one.
pub fn setting_row(title: SharedString, detail: SharedString, control: impl IntoElement, colors: Colors) -> Div {
    let control = div().flex_none().child(control);
    div().flex().items_center().gap(px(16.0)).child(about(title, detail, colors)).child(control)
}

impl RenderOnce for SettingsCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let icon = match self.icon {
            SettingsIcon::Usual(_) => None,
            SettingsIcon::Own(icon) => Some(icon),
        };
        let row = setting_row(self.title, self.detail, self.control, Colors::of(cx)).flex_1().min_w(px(0.0));
        div().flex().items_center().gap(px(10.0)).px(px(MARGIN)).py(px(10.0)).children(icon).child(row)
    }
}

impl RenderOnce for SettingsExpander {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Colors::of(cx);
        let state = window.use_keyed_state(self.id, cx, |_, _| false);
        let is_open = *state.read(cx);
        let toggle = move |_: &mut Window, cx: &mut App| {
            state.update(cx, |is_open, cx| {
                *is_open = !*is_open;
                cx.notify();
            })
        };
        let header = header(self.title.clone(), is_open, toggle).px(px(MARGIN)).py(px(10.0));
        let header = header.child(about(self.title, self.detail, colors)).child(arrow(is_open, colors));
        let rows = is_open.then(|| {
            let rows = self.rows.into_iter().map(|row| {
                let line = div().ml(px(2.0 * MARGIN)).mr(px(MARGIN)).h(px(1.0)).bg(colors.stroke);
                div().child(line).child(div().pl(px(2.0 * MARGIN)).pr(px(MARGIN)).py(px(10.0)).child(row))
            });
            div().flex().flex_col().children(rows)
        });
        div().id(self.id).child(header).children(rows)
    }
}

/// The colour of a line between two things.
pub fn hairline(cx: &App) -> gpui::Hsla {
    cx.theme().border
}
