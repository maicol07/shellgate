//! The icons on macOS: SF Symbols, which the system draws. Their licence does not let us ship them.

use std::{cell::RefCell, collections::HashMap, io::Cursor};

use base64::{Engine, prelude::BASE64_STANDARD};
use gpui::{App, Hsla, IntoElement, Styled, Window, prelude::*, px};
use gpui_component::Icon;
use gpui_winui::{
    icons::{Glyph, glyphs},
    paint::hsla,
    theme::Color,
};
use native_theme_gpui::native_theme::icons::{IconData, SfSymbolsLoader};

/// In points, enough for the largest icon of the app on a Retina screen.
const DRAWN: u32 = 64;

/// The SF Symbol in place of a glyph.
pub fn symbol_name(glyph: Glyph) -> Option<&'static str> {
    Some(match glyph {
        glyphs::ADD => "plus",
        glyphs::ALL_APPS => "square.grid.2x2",
        glyphs::BACK => "chevron.left",
        glyphs::BROOM => "paintbrush",
        glyphs::CANCEL => "xmark",
        glyphs::CHECK_MARK => "checkmark",
        glyphs::CHEVRON_DOWN => "chevron.down",
        glyphs::CHEVRON_RIGHT => "chevron.right",
        glyphs::CHEVRON_UP => "chevron.up",
        glyphs::CLOSE_PANE => "sidebar.trailing",
        glyphs::CLOUD => "cloud",
        glyphs::CLOUD_DOWNLOAD => "icloud.and.arrow.down",
        glyphs::CODE => "chevron.left.forwardslash.chevron.right",
        glyphs::COLOR => "paintpalette",
        glyphs::COMMAND_PROMPT => "terminal",
        glyphs::COMPLETED_SOLID => "checkmark.circle.fill",
        glyphs::CONTACT => "person.crop.circle",
        glyphs::COPY => "doc.on.doc",
        glyphs::DELETE => "trash",
        glyphs::DOCUMENT => "doc",
        glyphs::EDIT => "pencil",
        glyphs::ETHERNET => "cable.connector",
        glyphs::FOLDER => "folder",
        glyphs::GLOBAL_NAV_BUTTON => "sidebar.leading",
        glyphs::GLOBE => "globe",
        glyphs::HEALTH => "waveform.path.ecg",
        glyphs::HISTORY => "clock.arrow.circlepath",
        glyphs::HOME => "house",
        glyphs::INFO => "info.circle",
        glyphs::LIBRARY => "square.stack.3d.up",
        glyphs::LINK => "link",
        glyphs::MULTI_SELECT => "checklist",
        glyphs::NETWORK => "point.3.connected.trianglepath.dotted",
        glyphs::NEW_FOLDER => "folder.badge.plus",
        glyphs::OPEN_IN_NEW_WINDOW => "arrow.up.forward.square",
        glyphs::PACKAGE => "shippingbox",
        glyphs::PASTE => "doc.on.clipboard",
        glyphs::PC1 => "desktopcomputer",
        glyphs::PEOPLE => "person.2",
        glyphs::PERMISSIONS => "lock.shield",
        glyphs::PICTURE => "photo",
        glyphs::PIN => "pin",
        glyphs::PLAY => "play",
        glyphs::POWER_BUTTON => "power",
        glyphs::REFRESH => "arrow.clockwise",
        glyphs::REMOTE => "server.rack",
        glyphs::ROBOT => "cpu",
        glyphs::SEARCH => "magnifyingglass",
        glyphs::SETTINGS => "gearshape",
        glyphs::SHARE => "square.and.arrow.up",
        glyphs::STATUS_ERROR_FULL => "xmark.circle.fill",
        glyphs::STOP => "stop",
        glyphs::SYNC => "arrow.triangle.2.circlepath",
        glyphs::TAG => "tag",
        glyphs::TIME_LANGUAGE => "character.bubble",
        glyphs::UNPIN => "pin.slash",
        glyphs::UP => "arrow.up",
        glyphs::VIEW => "eye",
        _ => return None,
    })
}

/// A symbol as the library wants its icons: an SVG, here with the drawing of the system inside, which takes the colour
/// of the text.
fn draw(name: &str) -> Option<Vec<u8>> {
    let IconData::Rgba(drawn) = SfSymbolsLoader::new(name).size(DRAWN).load()? else { return None };
    let (width, height) = (drawn.width(), drawn.height());
    let mut png = Cursor::new(Vec::new());
    image::RgbaImage::from_raw(width, height, drawn.data().to_vec())?
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    let (side, png) = (width.max(height), BASE64_STANDARD.encode(png.into_inner()));
    let (x, y) = ((side - width) / 2, (side - height) / 2);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}"><image x="{x}" y="{y}" width="{width}" height="{height}" href="data:image/png;base64,{png}"/></svg>"#
    );
    Some(svg.into_bytes())
}

thread_local! {
    static SYMBOLS: RefCell<HashMap<Glyph, Option<Icon>>> = RefCell::default();
}

pub fn symbol(glyph: Glyph) -> Option<Icon> {
    SYMBOLS.with_borrow_mut(|symbols| {
        let drawn = || Some(Icon::default().data(&draw(symbol_name(glyph)?)?));
        symbols.entry(glyph).or_insert_with(drawn).clone()
    })
}

/// An SF Symbol, or the glyph of the font for those without one here.
#[derive(IntoElement)]
pub struct FontIcon {
    glyph: Glyph,
    size: f32,
    color: Option<Color>,
}

impl FontIcon {
    pub fn new(glyph: Glyph) -> Self {
        Self { glyph, size: 20.0, color: None }
    }

    pub fn font_size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn foreground(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
}

impl RenderOnce for FontIcon {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let color: Hsla = self.color.map_or_else(|| window.text_style().color, hsla);
        match symbol(self.glyph) {
            Some(icon) => icon.size(px(self.size)).flex_none().text_color(color).into_any_element(),
            None => {
                let icon = gpui_winui::FontIcon::new(self.glyph).font_size(self.size);
                self.color.into_iter().fold(icon, |icon, color| icon.foreground(color)).into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_has_every_symbol() {
        for name in gpui_winui::icons::catalog().iter().filter_map(|info| symbol_name(info.glyph)) {
            assert!(draw(name).is_some(), "{name}");
        }
    }
}
