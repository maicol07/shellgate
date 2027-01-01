//! The files of a directory.

use std::{path::PathBuf, rc::Rc};

use gpui::{App, SharedString};
use jiff::{Timestamp, tz::TimeZone};
use shellgate_core::{FileEntry, FileKind};

use crate::exchange::Offer;

pub type Offers = Rc<dyn Fn(Vec<usize>, &mut App) -> Option<Offer>>;
type Tell<T> = Rc<dyn Fn(T, &mut App)>;

/// It can be dragged to other programs, and takes what they drop. The keys that it does not use go to the page.
#[derive(Clone, gpui::IntoElement)]
pub struct FileList {
    pub id: &'static str,
    /// The path of the directory: another one starts from the top.
    pub place: SharedString,
    pub entries: Rc<Vec<FileEntry>>,
    pub selected: Vec<usize>,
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
