"""Builds symbols.ttf: the drawings of Fluent UI System Icons (MIT) at the codes of the Windows symbol font.

The app and gpui-winui ask for icons by those codes, and only Windows has that font. A test of the app checks that no
icon it uses is missing. To add one, add a line to ICONS and run, with the fonts of
https://github.com/microsoft/fluentui-system-icons (commit acc9fdaa5aa29883ff9acf9b5c944c18d2eb7331) in FOLDER:

    uv run --with fonttools==4.60.1 build.py FOLDER
"""

import json
import sys
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

# Code: drawing. A `*` at the end is for the filled one.
ICONS = {
    0xE10A: "dismiss", 0xE10B: "checkmark", 0xE11A: "search", 0xE171: "important*", 0xE700: "navigation",
    0xE70D: "chevron_down", 0xE70E: "chevron_up", 0xE70F: "edit", 0xE710: "add", 0xE711: "dismiss",
    0xE712: "more_horizontal", 0xE713: "settings", 0xE716: "people", 0xE718: "pin", 0xE71A: "stop", 0xE71B: "link",
    0xE71D: "apps_list", 0xE721: "search", 0xE72A: "arrow_right", 0xE72B: "arrow_left", 0xE72C: "arrow_clockwise",
    0xE72D: "share", 0xE734: "star", 0xE735: "star*", 0xE73E: "checkmark", 0xE74A: "arrow_up", 0xE74D: "delete",
    0xE74E: "save", 0xE753: "cloud", 0xE756: "window_console", 0xE762: "multiselect_ltr", 0xE768: "play",
    0xE769: "pause", 0xE76B: "chevron_left", 0xE76C: "chevron_right", 0xE774: "globe", 0xE775: "clock",
    0xE77A: "pin_off", 0xE77B: "person", 0xE77F: "clipboard_paste", 0xE787: "calendar_ltr", 0xE790: "color",
    0xE7A6: "arrow_redo", 0xE7A7: "arrow_undo", 0xE7B8: "box", 0xE7E8: "power", 0xE80F: "home", 0xE81C: "history",
    0xE839: "plug_connected", 0xE890: "eye", 0xE892: "previous", 0xE893: "next", 0xE894: "dismiss",
    0xE895: "arrow_sync", 0xE89F: "panel_left_contract", 0xE8A5: "document", 0xE8A7: "open", 0xE8AF: "remote",
    0xE8B3: "select_all_on", 0xE8B7: "folder", 0xE8B9: "image", 0xE8BB: "dismiss", 0xE8C6: "cut", 0xE8C8: "copy",
    0xE8D7: "key", 0xE8DB: "text_italic", 0xE8DC: "text_underline", 0xE8DD: "text_bold", 0xE8E5: "folder_open",
    0xE8EC: "tag", 0xE8F1: "library", 0xE8F4: "folder_add", 0xE8FB: "checkmark", 0xE915: "circle_small*",
    0xE921: "subtract", 0xE922: "maximize", 0xE923: "square_multiple", 0xE943: "code", 0xE946: "info",
    0xE95E: "heart_pulse", 0xE968: "network_check", 0xE96D: "chevron_up", 0xE96E: "chevron_down",
    0xE973: "chevron_left", 0xE974: "chevron_right", 0xE977: "desktop", 0xE99A: "bot", 0xE9AE: "subtract",
    0xEA38: "text_asterisk", 0xEA3B: "circle*", 0xEA99: "broom", 0xEB90: "dismiss_circle*", 0xEBD3: "cloud_arrow_down",
    0xEC61: "checkmark_circle*", 0xEC8F: "chevron_up_down", 0xEDD9: "caret_left*", 0xEDDA: "caret_right*",
    0xEDDB: "caret_up*", 0xEDDC: "caret_down*", 0xF136: "circle*", 0xF13C: "important*", 0xF13D: "dismiss*",
    0xF13E: "checkmark*", 0xF13F: "important*", 0xF78D: "eye",
}
# Drawn over the circle of 0xF136. The "i" is an "important" upside down.
INNER, UPSIDE_DOWN = {0xF13C, 0xF13D, 0xF13E, 0xF13F}, 0xF13F
EM = 2048

folder = Path(sys.argv[1])
fonts = {}
for style in ("Regular", "Filled"):
    font = TTFont(folder / f"FluentSystemIcons-{style}.ttf")
    names = json.loads((folder / f"FluentSystemIcons-{style}.json").read_text())
    fonts[style] = (font.getGlyphSet(), font.getBestCmap(), names, font["head"].unitsPerEm)

glyphs, missing = {".notdef": TTGlyphPen(None).glyph()}, []
for code, drawing in ICONS.items():
    style = "Filled" if drawing.endswith("*") else "Regular"
    outlines, cmap, names, em = fonts[style]
    # The sizes are drawn apart. 20 is the nearest to the 16 pixels of most icons, and each fills its own square.
    found = [n for s in (20, 16, 24) if (n := f"ic_fluent_{drawing.rstrip('*')}_{s}_{style.lower()}") in names]
    if not found:
        missing.append(drawing)
        continue
    glyph = outlines[cmap[names[found[0]]]]
    bounds = BoundsPen(outlines)
    glyph.draw(bounds)
    left, bottom, right, top = bounds.bounds
    size = EM / em
    # In the middle of the square, where the Windows ones are.
    x, y = (EM - (left + right) * size) / 2, (EM - (bottom + top) * size) / 2
    if abs(x) > EM / 8 or abs(y) > EM / 8:
        x, y = (EM - glyph.width * size) / 2, y if abs(y) > EM / 4 else 0
    turn = 1
    if code in INNER:
        size, turn = size / 2, -1 if code == UPSIDE_DOWN else 1
        x, y = EM / 2 - turn * (left + right) * size / 2, EM / 2 - turn * (bottom + top) * size / 2
    pen = TTGlyphPen(None)
    glyph.draw(TransformPen(pen, (turn * size, 0, 0, turn * size, x, y)))
    glyphs[f"u{code:04X}"] = pen.glyph()
if missing:
    sys.exit(f"no such drawings: {', '.join(missing)}")

# GPUI refuses on macOS a font without an "m", which it measures.
glyphs["m"] = TTGlyphPen(None).glyph()

build = FontBuilder(EM, isTTF=True)
build.setupGlyphOrder(list(glyphs))
build.setupCharacterMap({ord("m"): "m"} | {code: f"u{code:04X}" for code in ICONS})
build.setupGlyf(glyphs)
build.setupHorizontalMetrics({name: (EM, getattr(glyph, "xMin", 0)) for name, glyph in build.font["glyf"].glyphs.items()})
build.setupHorizontalHeader(ascent=EM, descent=0)
build.setupNameTable({
    # gpui-winui asks for this family. It is not the font of Windows, and it is never loaded there.
    "familyName": "Segoe Fluent Icons",
    "styleName": "Regular",
    "uniqueFontIdentifier": "Shellgate symbols",
    "fullName": "Shellgate symbols",
    "psName": "ShellgateSymbols",
    "copyright": "Drawings: Fluent UI System Icons, Copyright (c) 2020 Microsoft Corporation, MIT License",
})
build.setupOS2(sTypoAscender=EM, sTypoDescender=0, usWinAscent=EM, usWinDescent=0)
build.setupPost()
build.font["head"].created = build.font["head"].modified = 0
build.font.recalcTimestamp = False
build.save(Path(__file__).with_name("symbols.ttf"))
print(len(ICONS), "icons")
