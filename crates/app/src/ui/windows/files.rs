use gpui::{
    AnyElement, App, AsyncApp, Bounds, DragMoveEvent, Empty, ExternalPaths, IntoElement, MouseButton, ParentElement,
    Point, RenderOnce, SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_winui::{FontIcon, ListView, SelectionMode, icons::glyphs};
use jiff::tz::TimeZone;
use shellgate_core::{FileEntry, FileKind};

use crate::{
    exchange,
    hub::Colors,
    ui::{
        FileList,
        files::{Offers, name, size, time},
    },
};

const ROW_HEIGHT: f32 = 32.0;

/// A row that the mouse begins to drag.
struct DraggedRow {
    list: &'static str,
    rows: Vec<usize>,
    offer: Offers,
}

impl RenderOnce for FileList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window.use_keyed_state((self.id, 1usize), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        if self.takes_keys {
            window.focus(&focus, cx);
        }
        let colors = Colors::of(cx);
        let over = colors.stroke;
        let (labels, count) = (self.entries.clone(), self.entries.len());
        let (on_select, selected) = (self.on_select.clone(), self.selected.clone());
        let (id, on_drag_end) = (self.id, self.on_drag_end.clone());
        let (on_paths, on_row) = (self.on_drop.clone(), self.on_drop.clone());
        let zone = TimeZone::system();
        // The scroll position belongs to the directory.
        let list = ListView::new(SharedString::from(format!("{id}/{}", self.place)), count, move |index, _, _| {
            self.row(index, colors, &zone)
        })
        .selection_mode(SelectionMode::Extended)
        .selected(selected)
        .item_label(move |index| labels[index].name.clone().into())
        .on_selection_changed(move |event, _, cx| on_select(event.selected.clone(), cx))
        .size_full();
        div()
            .size_full()
            .rounded(px(4.0))
            .track_focus(&focus)
            // Windows drags in place of GPUI, so that other programs can take the files.
            .on_drag_move(move |event: &DragMoveEvent<DraggedRow>, window, cx| {
                let row = event.drag(cx);
                // On macOS GPUI drags inside the window, and other programs only take over outside.
                let inside = Bounds::new(Point::default(), window.viewport_size()).contains(&event.event.position);
                if row.list != id || (cfg!(not(windows)) && inside) {
                    return;
                }
                let (offer, rows) = (row.offer.clone(), row.rows.clone());
                cx.stop_active_drag(window);
                let Some(offer) = offer(rows, cx) else { return };
                let on_drag_end = on_drag_end.clone();
                // Windows calls the window back: nothing can be borrowed here. It ends when the button is released.
                cx.spawn(async move |cx: &mut AsyncApp| {
                    let error = exchange::drag(offer).err().map(|error| error.message().into());
                    cx.update(|cx| on_drag_end(error, cx));
                })
                .detach();
            })
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(over))
            .on_drop(move |paths: &ExternalPaths, _, cx| on_paths((paths.paths().to_vec(), None), cx))
            .drag_over::<DraggedRow>(move |style, _, _, _| style.bg(over))
            .on_drop(move |row: &DraggedRow, _, cx| {
                // It never left the window.
                if (row.offer)(row.rows.clone(), cx).is_some() {
                    on_row((Vec::new(), None), cx);
                }
            })
            .child(list)
    }
}

impl FileList {
    fn row(&self, index: usize, colors: Colors, zone: &TimeZone) -> AnyElement {
        let entry: &FileEntry = &self.entries[index];
        let glyph = match entry.kind {
            FileKind::Dir => glyphs::FOLDER,
            FileKind::File => glyphs::DOCUMENT,
            FileKind::Special => glyphs::LINK,
        };
        let small = |width: f32, text: String| {
            let cell = div().flex_none().w(px(width)).truncate().text_size(crate::ui::SMALL);
            cell.text_color(colors.secondary).child(text)
        };
        let rows = if self.selected.contains(&index) { self.selected.clone() } else { vec![index] };
        let on_open = self.on_open.clone();
        let row = div()
            .id(("entry", index))
            .w_full()
            .h(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(FontIcon::new(glyph).font_size(16.0))
            .child(div().flex_1().min_w(px(0.0)).truncate().child(name(entry)))
            .child(small(64.0, entry.owner.clone()))
            .child(small(72.0, size(entry)))
            .child(small(112.0, time(entry, zone)))
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                if event.click_count == 2 {
                    on_open(index, cx);
                }
            })
            .on_drag(DraggedRow { list: self.id, rows, offer: self.on_drag.clone() }, |_, _, _, cx| cx.new(|_| Empty));
        if entry.kind != FileKind::Dir {
            return row.into_any_element();
        }
        let (on_paths, on_row) = (self.on_drop.clone(), self.on_drop.clone());
        let (into, name) = (entry.name.clone(), entry.name.clone());
        row.rounded(px(4.0))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(colors.stroke))
            .on_drop(move |paths: &ExternalPaths, _, cx| on_paths((paths.paths().to_vec(), Some(into.clone())), cx))
            .drag_over::<DraggedRow>(move |style, _, _, _| style.bg(colors.stroke))
            .on_drop(move |row: &DraggedRow, _, cx| {
                if (row.offer)(row.rows.clone(), cx).is_some() {
                    on_row((Vec::new(), Some(name.clone())), cx);
                }
            })
            .into_any_element()
    }
}

/// As Explorer does, in the language of the user: a number counts for its value.
pub fn sort_by_name(entries: &mut [FileEntry]) {
    entries.sort_by_cached_key(|e| (sort_key(&e.name), e.name.clone()));
}

/// Two of these are compared by their bytes. It is empty for a name that Windows does not take.
#[cfg(windows)]
fn sort_key(name: &str) -> Vec<u8> {
    use windows::{
        Win32::{
            Foundation::LPARAM,
            Globalization::{LCMAP_SORTKEY, LCMapStringEx, LINGUISTIC_IGNORECASE, SORT_DIGITSASNUMBERS},
        },
        core::PCWSTR,
    };
    let name: Vec<u16> = name.encode_utf16().collect();
    let flags = LCMAP_SORTKEY | LINGUISTIC_IGNORECASE.0 | SORT_DIGITSASNUMBERS.0;
    // SAFETY: the lengths are those of the slices. No locale is that of the user.
    let map =
        |key: Option<&mut [u16]>| unsafe { LCMapStringEx(PCWSTR::null(), flags, &name, key, None, None, LPARAM(0)) };
    // For a key the lengths are in bytes, but the function is declared for text: half of this stays empty.
    let mut key = vec![0; usize::try_from(map(None)).unwrap_or(0)];
    let length = usize::try_from(map(Some(&mut key))).unwrap_or(0);
    key.into_iter().flat_map(u16::to_ne_bytes).take(length).collect()
}

/// Only to see these components on macOS.
#[cfg(not(windows))]
fn sort_key(name: &str) -> String {
    name.to_lowercase()
}
