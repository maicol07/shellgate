use gpui::{
    App, Div, FontWeight, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, TitlebarOptions,
    Window, div, prelude::*, px, relative,
};
use gpui_winui::{
    self as win, FontIcon, HorizontalAlignment,
    theme::{Thickness, keys},
};

use crate::{
    ui::{
        Button, Expander, ListGroup, ListStyle, Panel, Scopes, SettingsCard, SettingsExpander, SettingsGroup,
        SettingsIcon,
    },
    widgets::{Colors, total},
};

pub const TEXT: Pixels = px(14.0);
pub const MONO: &str = "Cascadia Mono";
pub const SMALL: Pixels = px(12.0);
/// The title of a pane, or of a question.
pub const TITLE: Pixels = px(20.0);

/// Whether the settings have a window of their own, and not a page.
pub const SETTINGS_WINDOW: bool = false;
/// Whether the windows can have the stronger tint of Mica.
pub const HAS_MICA: bool = true;

pub const LIST: ListStyle = ListStyle {
    row: 48.0,
    // That of an `Expander`, with the padding and the border of its content.
    header: 48.0,
    icon: 28.0,
    above: 4.0,
    around: 9.0,
    edge: 56.0,
    has_checks: true,
    has_bar: true,
    has_hover: true,
    hides_actions: false,
    has_frame: true,
    selected: |colors| colors.hover,
};

impl RenderOnce for ListGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_toggle = self.on_toggle;
        win::Expander::new(self.id)
            .when_some(self.header, |group, header| group.header(header))
            .accessibility_label(self.label)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .padding(Thickness::new(0.0, 4.0, 0.0, 4.0))
            .expanded(self.open)
            .w_full()
            .on_expanded_change(move |_, window, cx| on_toggle((), window, cx))
            .when_some(self.content, |group, content| group.content(content))
    }
}

impl RenderOnce for Expander {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_change = self.on_expanded_change;
        win::Expander::new(self.id)
            .header(self.header)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .expanded(self.expanded)
            .w_full()
            .on_expanded_change(move |open, window, cx| on_change(open, window, cx))
            .when_some(self.content, |expander, content| expander.content(content))
    }
}

impl RenderOnce for Scopes {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (on_change, selected) = (self.on_change, self.selected);
        let scopes = self.choices.into_iter().enumerate().map(move |(index, scope)| {
            let (on_change, checked) = (on_change.clone(), index == selected);
            let icon = FontIcon::new(scope.icon).font_size(16.0);
            // On the accent colour it takes the one of the text.
            let icon = match scope.tint {
                Some(tint) if !checked => icon.foreground(tint),
                _ => icon,
            };
            let label = scope.label;
            let content = div().flex().items_center().gap(px(8.0)).child(icon).child(label.clone());
            win::ToggleButton::new(("scope", index))
                .checked(checked)
                .accessibility_label(format!("{label}: {}", scope.count))
                .content(content.child(total(scope.count)).into_any_element())
                // A second click on a kind shows all of them again.
                .on_change(move |_, window, cx| on_change(if checked { 0 } else { index }, window, cx))
        });
        div().id(self.id).flex().flex_wrap().gap(px(6.0)).pb(px(8.0)).children(scopes)
    }
}

impl RenderOnce for Panel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Colors::of(cx);
        div()
            .w_full()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .children(self.title.map(|t| div().font_weight(FontWeight::SEMIBOLD).child(t)))
            .child(self.content)
    }
}

/// What a system is, one thing at a time.
pub fn fact(label: SharedString, value: String, colors: Colors) -> Div {
    let label = div().text_size(SMALL).text_color(colors.secondary).child(label);
    div().flex().flex_col().child(label).child(value)
}

/// The buttons at the end of a form.
pub fn answers(yes: Button, no: Button) -> Div {
    div().flex().gap(px(8.0)).px(px(24.0)).py(px(16.0)).children(in_order(yes, no))
}

/// The two answers to a question.
pub fn in_order(yes: Button, no: Button) -> [Button; 2] {
    [yes, no]
}

/// The bar of a window that only asks something: it is drawn by `title_bar`.
pub fn titlebar(title: SharedString) -> TitlebarOptions {
    TitlebarOptions { title: Some(title), appears_transparent: true, ..Default::default() }
}

pub fn title_bar(title: SharedString) -> impl IntoElement {
    win::TitleBar::new("title-bar").title(title).window_title_bar(cfg!(target_os = "macos"))
}

impl RenderOnce for SettingsGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let title = self.title.map(|t| div().pt(px(16.0)).pb(px(4.0)).font_weight(FontWeight::SEMIBOLD).child(t));
        div().flex().flex_col().gap(px(4.0)).children(title).children(self.cards)
    }
}

/// What a setting is, on as many lines as it needs.
fn about(title: SharedString, detail: SharedString, colors: Colors) -> Div {
    let detail = div().text_size(SMALL).text_color(colors.secondary).child(detail);
    div().flex_1().min_w(px(0.0)).flex().flex_col().line_height(relative(1.4)).child(title).child(detail)
}

/// A setting inside another one.
pub fn setting_row(title: SharedString, detail: SharedString, control: impl IntoElement, colors: Colors) -> Div {
    let control = div().flex_none().child(control);
    div().flex().items_center().gap(px(16.0)).child(about(title, detail, colors)).child(control)
}

/// That of the Windows Community Toolkit.
impl RenderOnce for SettingsCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Colors::of(cx);
        let icon = match self.icon {
            SettingsIcon::Usual(glyph) => FontIcon::new(glyph).font_size(20.0).into_any_element(),
            SettingsIcon::Own(icon) => icon,
        };
        div()
            .flex()
            .items_center()
            .gap(px(20.0))
            .p(px(16.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .child(icon)
            .child(setting_row(self.title, self.detail, self.control, colors).flex_1().min_w(px(0.0)))
    }
}

/// That of the Windows Community Toolkit.
impl RenderOnce for SettingsExpander {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = Colors::of(cx);
        let header = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(20.0))
            .py(px(16.0))
            .child(FontIcon::new(self.icon).font_size(20.0))
            .child(about(self.title.clone(), self.detail, colors));
        let rows = self.rows.into_iter().enumerate().map(|(i, row)| {
            // Under the title, not under the icon.
            let row = div().pl(px(56.0)).pr(px(16.0)).py(px(12.0)).child(row);
            if i > 0 { row.border_t_1().border_color(colors.stroke) } else { row }
        });
        win::Expander::new(self.id)
            .header(header.into_any_element())
            .accessibility_label(self.title)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .padding(Thickness::default())
            .w_full()
            .content(div().w_full().flex().flex_col().children(rows).into_any_element())
    }
}

/// The colour of a line between two things.
pub fn hairline(cx: &App) -> gpui::Hsla {
    win::paint::hsla(crate::ui::active_theme(cx).color(keys::CARD_STROKE_COLOR_DEFAULT))
}
