//! The colours and the small pieces that the pages share.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::ui::{
    Body, Button, FontIcon, Header, Screen, ToolTipExt, active_theme, fact,
    icons::{Glyph, glyphs},
    paint::hsla,
    theme::{Color, ThemeVariant, keys},
};
use gpui::{
    AnyElement, App, ClickEvent, Hsla, Image, IntoElement, ParentElement, SharedString, Styled, Window, div,
    prelude::*, px, relative,
};
use shellgate_core::{Item, Kind};

use crate::text;

#[derive(Clone, Copy)]
pub struct Colors {
    pub primary: Hsla,
    pub secondary: Hsla,
    pub stroke: Hsla,
    pub card: Hsla,
    /// For what covers something else.
    pub solid: Hsla,
    /// Under the mouse, or selected.
    pub hover: Hsla,
    pub accent: Hsla,
    pub is_dark: bool,
    pub success: Color,
    pub critical: Color,
}

impl Colors {
    pub fn of(cx: &App) -> Self {
        let theme = active_theme(cx);
        Self {
            primary: hsla(theme.color(keys::TEXT_FILL_COLOR_PRIMARY)),
            secondary: hsla(theme.color(keys::TEXT_FILL_COLOR_SECONDARY)),
            stroke: crate::ui::hairline(cx),
            solid: hsla(theme.color(keys::SOLID_BACKGROUND_FILL_COLOR_QUARTERNARY)),
            card: hsla(theme.color(keys::CARD_BACKGROUND_FILL_COLOR_DEFAULT)),
            hover: hsla(theme.color(keys::SUBTLE_FILL_COLOR_SECONDARY)),
            accent: hsla(theme.color(keys::ACCENT_TEXT_FILL_COLOR_PRIMARY_BRUSH)),
            is_dark: theme.variant() == ThemeVariant::Dark,
            success: theme.color(keys::SYSTEM_FILL_COLOR_SUCCESS),
            critical: theme.color(keys::SYSTEM_FILL_COLOR_CRITICAL),
        }
    }
}

/// How many there are of something.
pub fn total(count: usize) -> gpui::Div {
    // Dimmed, not coloured: it must also hold on the accent colour.
    div().opacity(0.7).font_weight(gpui::FontWeight::NORMAL).child(count.to_string())
}

/// What goes in a page, one below the other.
pub fn column() -> gpui::Div {
    div().w_full().flex().flex_col().gap(px(8.0))
}

/// A page that scrolls.
pub fn document(id: &'static str, max_width: Option<f32>, header: Header, content: gpui::Div) -> Screen {
    let body = Body::Document { id, content: content.into_any_element(), scroll: None, max_width };
    Screen { id: id.into(), header: Some(header), search: None, scopes: None, body }
}

/// A button with only an icon, which its tooltip explains.
#[derive(IntoElement)]
pub struct IconButton {
    id: &'static str,
    label: SharedString,
    button: Button,
}

pub fn icon_button(id: &'static str, glyph: Glyph, label: SharedString) -> IconButton {
    let icon = FontIcon::new(glyph).font_size(16.0).into_any_element();
    let button = Button::new(id).subtle().accessibility_label(label.clone()).content(icon);
    IconButton { id, label, button }
}

impl IconButton {
    pub fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.button = self.button.tab_stop(tab_stop);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.button = self.button.disabled(disabled);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.button = self.button.on_click(handler);
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.button.tool_tip((self.id, 1usize), self.label).below()
    }
}

pub fn production(colors: Colors) -> gpui::Div {
    div()
        .flex_none()
        .px(px(8.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(hsla(colors.critical))
        .bg(hsla(colors.critical.with_opacity(0.14)))
        .text_color(hsla(colors.critical))
        .text_size(crate::ui::SMALL)
        .child(tr!("Production"))
}

pub fn two_lines(first: impl Into<SharedString>, second: impl Into<SharedString>, colors: Colors) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.0))
        .line_height(relative(1.4))
        .child(div().truncate().child(first.into()))
        .child(div().truncate().text_size(crate::ui::SMALL).text_color(colors.secondary).child(second.into()))
}

pub fn field(label: SharedString, value: &str, colors: Colors) -> Option<gpui::Div> {
    (!value.is_empty()).then(|| fact(label, value.to_string(), colors))
}

pub fn used(item: &Item) -> SharedString {
    item.last_used.map(|t| text::ago(now().saturating_sub(t))).unwrap_or_default()
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The icon chosen for a connection, or the one of its kind.
pub fn picture(icons: &HashMap<String, Arc<Image>>, item: &Item, size: f32, colors: Colors) -> AnyElement {
    match icons.get(&item.id) {
        Some(icon) => logo(icon, size).into_any_element(),
        None => tile(item.kind, size, colors).into_any_element(),
    }
}

pub fn logo(icon: &Arc<Image>, size: f32) -> gpui::Div {
    // Most logos are made for a light page: on a dark one some would disappear.
    let frame = div().size(px(size)).flex_none().p(px(size * 0.1)).rounded(px(size * 0.2)).bg(gpui::white());
    frame.child(gpui::img(icon.clone()).size_full())
}

/// The icon of a kind, on its colour.
pub fn tile(kind: Kind, size: f32, colors: Colors) -> gpui::Div {
    let tint = tint(kind, colors);
    // Too small for a frame.
    let (icon, back) = if size < 20.0 { (size, 0.0) } else { (size * 0.57, 0.16) };
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.2))
        .bg(hsla(tint.with_opacity(back)))
        .child(FontIcon::new(glyph(kind)).font_size(icon).foreground(tint))
}

/// The colour of a kind of connection.
pub fn tint(kind: Kind, colors: Colors) -> Color {
    let (dark, light) = match kind {
        Kind::Server => (0xFF60CDFF, 0xFF005FB8),
        Kind::Container => (0xFF4FD1C5, 0xFF0B7A75),
        Kind::Service => (0xFFC79BFF, 0xFF7A3EC2),
        Kind::Kubernetes => (0xFF8FA8FF, 0xFF3A5BD0),
        Kind::Aws => (0xFFFFB35C, 0xFFB35900),
        Kind::Shell => (0xFF7BD66F, 0xFF2E7D32),
        Kind::Local => (0xFFA9BCD0, 0xFF4A6078),
        Kind::Other => (0xFFB8B8B8, 0xFF5F5F5F),
    };
    Color::from_argb(if colors.is_dark { dark } else { light })
}

/// A tag of a connection.
pub fn tag(text: &str, colors: Colors) -> gpui::Div {
    div()
        .flex_none()
        .px(px(8.0))
        .rounded(px(10.0))
        .bg(colors.accent.opacity(0.14))
        .text_color(colors.accent)
        .text_size(crate::ui::SMALL)
        .child(text.to_string())
}

pub fn glyph(kind: Kind) -> Glyph {
    match kind {
        Kind::Server => glyphs::REMOTE,
        Kind::Container => glyphs::PACKAGE,
        Kind::Service => glyphs::LIBRARY,
        Kind::Kubernetes => glyphs::NETWORK,
        Kind::Aws => glyphs::CLOUD,
        Kind::Local => glyphs::PC1,
        Kind::Shell => Glyph::new('\u{E756}'),
        Kind::Other => glyphs::LINK,
    }
}
