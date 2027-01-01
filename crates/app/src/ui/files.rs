//! The files of a directory.

use std::{cmp::Ordering, path::PathBuf, rc::Rc};

use gpui::{App, SharedString};
use jiff::{Timestamp, tz::TimeZone};
use shellgate_core::{FileEntry, FileKind};

use super::system::sort_by_name;
use crate::exchange::Offer;

pub type Offers = Rc<dyn Fn(Vec<usize>, &mut App) -> Option<Offer>>;
type Tell<T> = Rc<dyn Fn(T, &mut App)>;

/// On Windows the list has no titles to choose another one.
#[cfg_attr(any(windows, feature = "winui"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Column {
    #[default]
    Name,
    Time,
    Size,
    Owner,
}

/// How the files are sorted. The directories always come first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Order {
    pub column: Column,
    pub is_descending: bool,
}

impl Order {
    /// Those that are the same are by name.
    pub fn sort(self, entries: &mut [FileEntry]) {
        sort_by_name(entries);
        if self == (Self { column: Column::Name, is_descending: true }) {
            entries.reverse();
        }
        // The others show no size.
        let size = |e: &FileEntry| if e.kind == FileKind::File { e.size } else { 0 };
        entries.sort_by(|a, b| {
            let order = match self.column {
                Column::Name => Ordering::Equal,
                Column::Time => a.modified.cmp(&b.modified),
                Column::Size => size(a).cmp(&size(b)),
                Column::Owner => a.owner.cmp(&b.owner),
            };
            let order = if self.is_descending { order.reverse() } else { order };
            (a.kind != FileKind::Dir).cmp(&(b.kind != FileKind::Dir)).then(order)
        });
    }
}

/// It can be dragged to other programs, and takes what they drop. The keys that it does not use go to the page.
#[derive(Clone, gpui::IntoElement)]
pub struct FileList {
    pub id: &'static str,
    /// The path of the directory: another one starts from the top.
    pub place: SharedString,
    pub entries: Rc<Vec<FileEntry>>,
    pub selected: Vec<usize>,
    /// How the page has sorted them.
    #[cfg_attr(any(windows, feature = "winui"), allow(dead_code))]
    pub order: Order,
    #[cfg_attr(any(windows, feature = "winui"), allow(dead_code))]
    pub on_sort: Tell<Order>,
    /// Whether it takes the keyboard now.
    pub takes_keys: bool,
    pub on_select: Tell<Vec<usize>>,
    pub on_open: Tell<usize>,
    /// What other programs receive of these.
    pub on_drag: Offers,
    /// With the reason, if it could not start.
    pub on_drag_end: Tell<Option<SharedString>>,
    /// Without paths when it comes from one of these lists. The name is of the directory under the mouse.
    pub on_drop: Tell<(Vec<PathBuf>, Option<String>)>,
}

/// A name can contain line breaks.
pub(super) fn name(entry: &FileEntry) -> String {
    entry.name.replace(char::is_control, "\u{FFFD}")
}

pub(super) fn size(entry: &FileEntry) -> String {
    if entry.kind == FileKind::File { humansize::format_size(entry.size, humansize::WINDOWS) } else { String::new() }
}

pub(super) fn time(entry: &FileEntry, zone: &TimeZone) -> String {
    let time = entry.modified.and_then(|t| Timestamp::from_second(i64::try_from(t).ok()?).ok());
    time.map(|t| t.to_zoned_datetime(zone.clone()).strftime("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> FileEntry {
        let name = name.into();
        FileEntry { name, kind: FileKind::File, link: false, size: 0, modified: None, owner: String::new() }
    }

    #[test]
    fn directories_stay_first_in_every_order() {
        let entry = |name, kind, size, modified| FileEntry { kind, size, modified, ..file(name) };
        let mut entries = vec![
            entry("b", FileKind::File, 1, Some(3)),
            entry("C", FileKind::File, 9, None),
            entry("a", FileKind::File, 1, Some(5)),
            entry("y", FileKind::Dir, 4096, Some(1)),
            entry("z", FileKind::Dir, 64, Some(2)),
        ];
        let mut sorted = |column, is_descending| {
            Order { column, is_descending }.sort(&mut entries);
            entries.iter().map(|e| e.name.as_str()).collect::<String>()
        };
        assert_eq!(sorted(Column::Size, true), "yzCab");
        assert_eq!(sorted(Column::Size, false), "yzabC");
        assert_eq!(sorted(Column::Time, true), "zyabC");
        assert_eq!(sorted(Column::Name, true), "zyCba");
        assert_eq!(sorted(Column::Owner, true), "yzabC");
    }

    /// As Finder does. The list of Windows is by letter.
    #[cfg(all(target_os = "macos", not(feature = "winui")))]
    #[test]
    fn numbers_in_names_are_in_order() {
        let mut entries: Vec<_> = ["item-10", "Item-2", "item-1", "été", "zoo", "item-02"].map(file).into();
        Order::default().sort(&mut entries);
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["été", "item-1", "item-02", "Item-2", "item-10", "zoo"]);
    }

    /// The names come from other systems, and the comparison of macOS contradicts itself with some.
    #[test]
    fn any_name_can_be_sorted() {
        let parts = [
            "0", "007", "10", "a", "A", "é", "e\u{301}", "ß", "-", "_", " ", ".", "日", "١", "½", "\u{200d}", "😀",
            "\0", "I", "ı",
        ];
        let mut seed: u64 = 12345;
        let mut next = |end: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize % end
        };
        let mut name = || (0..next(7)).map(|_| parts[next(parts.len())]).collect::<String>();
        let mut entries: Vec<_> = (0..5000).map(|_| file(&name())).collect();
        Order::default().sort(&mut entries);
        let once = entries.clone();
        entries.reverse();
        Order::default().sort(&mut entries);
        assert!(entries == once, "the order depends on the one before");
    }
}
