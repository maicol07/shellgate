//! The files in a table of AppKit, as in the list of Finder.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{App, AsyncApp, IntoElement, RenderOnce, Window, div};
use jiff::tz::TimeZone;
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSControl, NSControlTextEditingDelegate, NSDragOperation, NSDraggingInfo,
    NSDraggingSession, NSEvent, NSFilePromiseReceiver, NSFont, NSImageView, NSLineBreakMode, NSPasteboardTypeFileURL,
    NSPasteboardURLReadingFileURLsOnlyKey, NSPasteboardWriting, NSTableCellView, NSTableColumn, NSTableView,
    NSTableViewDataSource, NSTableViewDelegate, NSTableViewDropOperation, NSTableViewStyle, NSTextAlignment,
    NSTextField, NSUserInterfaceItemIdentification, NSView, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSIndexSet, NSMutableIndexSet, NSNotification, NSNumber, NSPoint, NSRect, NSSize,
    NSSortDescriptor, NSString, NSURL,
};
use objc2_uniform_type_identifiers::{UTType, UTTypeData, UTTypeFolder, UTTypeSymbolicLink};
use shellgate_core::{FileEntry, FileKind};

use super::appkit::Native;
use crate::{
    exchange,
    ui::{
        FileList,
        files::{Column, Order, name, size, time},
    },
};

const LINE: f64 = 24.0;
const ICON: f64 = 16.0;
/// The codes of Return, Enter, Backspace and Escape.
const FOR_THE_PAGE: [u16; 4] = [36, 76, 51, 53];
const NAME: &str = "name";
const TIME: &str = "time";
const SIZE: &str = "size";
const OWNER: &str = "owner";
/// The columns, with their first width and the least one.
const COLUMNS: [(&str, Column, f64, f64); 4] = [
    (NAME, Column::Name, 220.0, 120.0),
    (TIME, Column::Time, 120.0, 60.0),
    (SIZE, Column::Size, 72.0, 50.0),
    (OWNER, Column::Owner, 72.0, 40.0),
];

type Writer = Retained<ProtocolObject<dyn NSPasteboardWriting>>;

struct Held {
    app: AsyncApp,
    zone: TimeZone,
    /// As the page wants it now.
    list: RefCell<FileList>,
    /// What the user chose, which the page does not know yet.
    pending: Cell<usize>,
    /// Whether it is the page that changes the table, not the user.
    is_ours: Cell<bool>,
    /// What is left to give of a drag that begins.
    writers: RefCell<Vec<(usize, Writer)>>,
}

define_class!(
    /// Gives the files to the table, and hears what the user does with them.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Held]
    struct Source;

    unsafe impl NSObjectProtocol for Source {}

    impl Source {
        #[unsafe(method(open:))]
        fn open(&self, table: &NSTableView) {
            // Not with a double click on the titles.
            if let Ok(row) = usize::try_from(table.clickedRow()) {
                self.tell_rows(move |list, cx| (list.on_open)(row, cx));
            }
        }
    }

    unsafe impl NSControlTextEditingDelegate for Source {}

    unsafe impl NSTableViewDataSource for Source {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn count(&self, _: &NSTableView) -> isize {
            self.ivars().list.borrow().entries.len() as isize
        }

        #[unsafe(method_id(tableView:pasteboardWriterForRow:))]
        fn writer(&self, table: &NSTableView, row: isize) -> Option<Writer> {
            self.write(table, row)
        }

        #[unsafe(method(tableView:sortDescriptorsDidChange:))]
        fn sorted(&self, table: &NSTableView, _: &NSArray<NSSortDescriptor>) {
            if let Some(order) = order(table).filter(|_| !self.ivars().is_ours.get()) {
                self.tell(move |list, cx| (list.on_sort)(order, cx));
            }
        }

        #[unsafe(method(tableView:draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _: &NSTableView, _: &NSDraggingSession, _: NSPoint, _: NSDragOperation) {
            self.ivars().writers.take();
            self.tell(|list, cx| (list.on_drag_end)(None, cx));
        }

        #[unsafe(method(tableView:validateDrop:proposedRow:proposedDropOperation:))]
        fn validate(
            &self,
            table: &NSTableView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            row: isize,
            operation: NSTableViewDropOperation,
        ) -> NSDragOperation {
            let source = info.draggingSource();
            // SAFETY: the type is a constant of AppKit.
            let files = NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]);
            // The promises of other programs are not supported.
            if source.is_none() && info.draggingPasteboard().availableTypeFromArray(&files).is_none() {
                return NSDragOperation::None;
            }
            if self.directory(row, operation).is_none() {
                let me: *const NSTableView = table;
                if source.is_some_and(|source| std::ptr::eq(Retained::as_ptr(&source).cast(), me)) {
                    return NSDragOperation::None;
                }
                // The whole table.
                table.setDropRow_dropOperation(-1, NSTableViewDropOperation::On);
            }
            NSDragOperation::Copy
        }

        #[unsafe(method(tableView:acceptDrop:row:dropOperation:))]
        fn accept(
            &self,
            _: &NSTableView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            row: isize,
            operation: NSTableViewDropOperation,
        ) -> Bool {
            self.take(info, row, operation).into()
        }
    }

    unsafe impl NSTableViewDelegate for Source {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view(&self, table: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            self.shown(table, column, row)
        }

        /// What the user types goes to the first name that starts so.
        #[unsafe(method_id(tableView:typeSelectStringForTableColumn:row:))]
        fn typed(&self, _: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSString>> {
            self.written(column, row)
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selected(&self, notification: &NSNotification) {
            if self.ivars().is_ours.get() {
                return;
            }
            let table = notification.object().and_then(|object| object.downcast::<NSTableView>().ok());
            if let Some(table) = table {
                let rows = rows(&table.selectedRowIndexes());
                self.tell_rows(move |list, cx| (list.on_select)(rows, cx));
            }
        }
    }
);

impl Source {
    fn new(list: FileList, main: MainThreadMarker, cx: &App) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Held {
            app: cx.to_async(),
            zone: TimeZone::system(),
            list: RefCell::new(list),
            pending: Cell::default(),
            is_ours: Cell::default(),
            writers: RefCell::default(),
        });
        // SAFETY: `init` is the designated initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }

    /// Tells the page as soon as GPUI can.
    fn tell(&self, tell: impl FnOnce(&FileList, &mut App) + 'static) {
        let held = self.ivars();
        held.pending.set(held.pending.get() + 1);
        let me = Message::retain(self);
        held.app
            .spawn(async move |cx| {
                let held = me.ivars();
                held.pending.set(held.pending.get() - 1);
                let list = held.list.borrow().clone();
                cx.update(|cx| tell(&list, cx));
            })
            .detach();
    }

    /// Like `tell`, unless the rows are of other files by then.
    fn tell_rows(&self, tell: impl FnOnce(&FileList, &mut App) + 'static) {
        let entries = self.ivars().list.borrow().entries.clone();
        self.tell(move |list, cx| {
            if Rc::ptr_eq(&list.entries, &entries) {
                tell(list, cx);
            }
        });
    }

    fn take(&self, info: &ProtocolObject<dyn NSDraggingInfo>, row: isize, operation: NSTableViewDropOperation) -> bool {
        let is_ours = info.draggingSource().is_some();
        let paths = if is_ours { Vec::new() } else { paths(info) };
        if !is_ours && paths.is_empty() {
            return false;
        }
        let into = self.directory(row, operation);
        self.tell(move |list, cx| (list.on_drop)((paths, into), cx));
        true
    }

    /// The directory under the mouse.
    fn directory(&self, row: isize, operation: NSTableViewDropOperation) -> Option<String> {
        let list = self.ivars().list.borrow();
        let entry = list.entries.get(usize::try_from(row).ok()?)?;
        (operation == NSTableViewDropOperation::On && entry.kind == FileKind::Dir).then(|| entry.name.clone())
    }

    /// The table asks for the rows one at a time, but they are of one drag.
    fn write(&self, table: &NSTableView, row: isize) -> Option<Writer> {
        let row = usize::try_from(row).ok()?;
        let held = self.ivars();
        let take = || {
            let mut writers = held.writers.borrow_mut();
            let index = writers.iter().position(|(r, _)| *r == row)?;
            Some(writers.swap_remove(index).1)
        };
        if let Some(writer) = take() {
            return Some(writer);
        }
        let dragged = if table.isRowSelected(row as isize) { rows(&table.selectedRowIndexes()) } else { vec![row] };
        let on_drag = held.list.borrow().on_drag.clone();
        // AppKit asks for it with the mouse, outside of what GPUI does.
        let offer = held.app.update(|cx| on_drag(dragged.clone(), cx))?;
        held.writers.replace(dragged.into_iter().zip(exchange::writers(offer).into_iter().map(|(w, _)| w)).collect());
        take()
    }

    fn shown(&self, table: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
        let list = self.ivars().list.borrow();
        let entry = list.entries.get(usize::try_from(row).ok()?)?;
        let id = column?.identifier();
        // SAFETY: nothing owns the views, which are not in a nib.
        let used = unsafe { table.makeViewWithIdentifier_owner(&id, None) };
        let used = used.and_then(|view| view.downcast::<NSTableCellView>().ok());
        let id = id.to_string();
        let cell = used.unwrap_or_else(|| cell(&id, self.mtm()));
        let text = match id.as_str() {
            NAME => name(entry),
            TIME => time(entry, &self.ivars().zone),
            SIZE => size(entry),
            _ => entry.owner.clone(),
        };
        // SAFETY: both are in the cell.
        let (field, image) = unsafe { (cell.textField(), cell.imageView()) };
        if let Some(field) = field {
            field.setStringValue(&NSString::from_str(&text));
        }
        if let Some(image) = image {
            image.setImage(Some(&NSWorkspace::sharedWorkspace().iconForContentType(&kind(entry))));
        }
        Some(Retained::into_super(cell))
    }

    fn written(&self, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSString>> {
        let list = self.ivars().list.borrow();
        let entry = list.entries.get(usize::try_from(row).ok()?)?;
        (column?.identifier().to_string() == NAME).then(|| NSString::from_str(&entry.name))
    }

    fn change(&self, change: impl FnOnce()) {
        self.ivars().is_ours.set(true);
        change();
        self.ivars().is_ours.set(false);
    }
}

fn rows(set: &NSIndexSet) -> Vec<usize> {
    let first = std::iter::successors(Some(set.firstIndex()), |row| Some(set.indexGreaterThanIndex(*row)));
    first.take(set.count()).collect()
}

fn paths(info: &ProtocolObject<dyn NSDraggingInfo>) -> Vec<PathBuf> {
    // SAFETY: the key is a constant of AppKit, and its value is a boolean.
    let found = unsafe {
        let only_files: &AnyObject = &NSNumber::new_bool(true);
        let options = NSDictionary::from_slices(&[NSPasteboardURLReadingFileURLsOnlyKey], &[only_files]);
        info.draggingPasteboard().readObjectsForClasses_options(&NSArray::from_slice(&[NSURL::class()]), Some(&options))
    };
    let urls = found.into_iter().flat_map(|found| found.to_vec());
    urls.filter_map(|url| url.downcast::<NSURL>().ok()?.to_file_path()).collect()
}

/// For the icon that the system has for it.
fn kind(entry: &FileEntry) -> Retained<UTType> {
    // SAFETY: they are constants of the system.
    let (folder, link, data) = unsafe { (UTTypeFolder, UTTypeSymbolicLink, UTTypeData) };
    match entry.kind {
        FileKind::Dir => folder.retain(),
        FileKind::Special => link.retain(),
        FileKind::File => {
            let extension = Path::new(&entry.name).extension().map(|e| NSString::from_str(&e.to_string_lossy()));
            extension.and_then(|e| UTType::typeWithFilenameExtension(&e)).unwrap_or_else(|| data.retain())
        }
    }
}

fn cell(id: &str, main: MainThreadMarker) -> Retained<NSTableCellView> {
    let is_name = id == NAME;
    let frame = |x: f64, height: f64, width: f64| {
        NSRect::new(NSPoint::new(x, (LINE - height) / 2.0), NSSize::new(width, height))
    };
    let cell = NSTableCellView::initWithFrame(NSTableCellView::alloc(main), frame(0.0, LINE, 100.0));
    cell.setIdentifier(Some(&NSString::from_str(id)));
    let middle = NSAutoresizingMaskOptions::ViewMinYMargin | NSAutoresizingMaskOptions::ViewMaxYMargin;
    let field = NSTextField::labelWithString(&NSString::new(), main);
    field.setFont(Some(&NSFont::systemFontOfSize(if is_name { 13.0 } else { 11.0 })));
    field.setLineBreakMode(if is_name {
        NSLineBreakMode::ByTruncatingMiddle
    } else {
        NSLineBreakMode::ByTruncatingTail
    });
    if !is_name {
        field.setTextColor(Some(&NSColor::secondaryLabelColor()));
    }
    if id == SIZE {
        field.setAlignment(NSTextAlignment::Right);
    }
    let left = if is_name { ICON + 6.0 } else { 0.0 };
    field.setFrame(frame(left, field.fittingSize().height, 100.0 - left));
    field.setAutoresizingMask(middle | NSAutoresizingMaskOptions::ViewWidthSizable);
    cell.addSubview(&field);
    // SAFETY: both are in the cell, which lives as long as they do.
    unsafe { cell.setTextField(Some(&field)) };
    if is_name {
        let image = NSImageView::initWithFrame(NSImageView::alloc(main), frame(0.0, ICON, ICON));
        image.setAutoresizingMask(middle);
        cell.addSubview(&image);
        // SAFETY: as above.
        unsafe { cell.setImageView(Some(&image)) };
    }
    cell
}

define_class!(
    /// A table that leaves to the page the keys that open a file and go back.
    #[unsafe(super(NSTableView))]
    #[thread_kind = MainThreadOnly]
    struct Table;

    impl Table {
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if FOR_THE_PAGE.contains(&event.keyCode()) {
                // SAFETY: it is the view around, which lives as long as this.
                if let Some(next) = unsafe { self.nextResponder() } {
                    next.keyDown(event);
                }
                return;
            }
            // SAFETY: the method of the class above.
            let () = unsafe { msg_send![super(self), keyDown: event] };
        }
    }
);

fn descriptor(order: Order) -> Retained<NSSortDescriptor> {
    let id = COLUMNS.iter().find(|c| c.1 == order.column).map(|c| NSString::from_str(c.0));
    NSSortDescriptor::sortDescriptorWithKey_ascending(id.as_deref(), !order.is_descending)
}

/// What the titles of the table show.
fn order(table: &NSTableView) -> Option<Order> {
    let first = table.sortDescriptors().firstObject()?;
    let id = first.key()?.to_string();
    let column = COLUMNS.iter().find(|c| c.0 == id)?.1;
    Some(Order { column, is_descending: !first.ascending() })
}

fn table(main: MainThreadMarker) -> Retained<NSControl> {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(500.0, 200.0));
    // SAFETY: `initWithFrame:` is the designated initializer of `NSTableView`.
    let table: Retained<Table> = unsafe { msg_send![Table::alloc(main), initWithFrame: frame] };
    for (id, kind, width, least) in COLUMNS {
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(main), &NSString::from_str(id));
        column.setWidth(width);
        column.setMinWidth(least);
        // The first click gives the newest, and the largest, as in Finder.
        let is_descending = matches!(kind, Column::Time | Column::Size);
        column.setSortDescriptorPrototype(Some(&descriptor(Order { column: kind, is_descending })));
        if id == SIZE {
            column.headerCell().setAlignment(NSTextAlignment::Right);
        }
        table.addTableColumn(&column);
    }
    table.setStyle(NSTableViewStyle::Inset);
    table.setRowHeight(LINE);
    table.setUsesAlternatingRowBackgroundColors(true);
    table.setBackgroundColor(&NSColor::clearColor());
    table.setAllowsMultipleSelection(true);
    table.setColumnAutoresizingStyle(
        objc2_app_kit::NSTableViewColumnAutoresizingStyle::FirstColumnOnlyAutoresizingStyle,
    );
    table.setDraggingSourceOperationMask_forLocal(NSDragOperation::Copy, true);
    table.setDraggingSourceOperationMask_forLocal(NSDragOperation::Copy, false);
    // SAFETY: the type is a constant of AppKit. The others are those of our own promises.
    let mut types = vec![unsafe { NSPasteboardTypeFileURL }.retain()];
    types.extend(NSFilePromiseReceiver::readableDraggedTypes().to_vec());
    table.registerForDraggedTypes(&NSArray::from_retained_slice(&types));
    Retained::into_super(Retained::into_super(table))
}

impl RenderOnce for FileList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (Some(native), Some(main)) = (Native::of(self.id.into(), window, cx, table), MainThreadMarker::new())
        else {
            return div();
        };
        let table = native.control.downcast_ref::<NSTableView>().expect("it was made as a table");
        let (first, id) = (self.clone(), (self.id, 1usize));
        // The table does not keep it.
        let source = window.use_keyed_state(id, cx, |_, cx| {
            let source = Source::new(first, main, cx);
            // SAFETY: the methods exist, and the source lives as long as the table.
            unsafe {
                table.setDataSource(Some(ProtocolObject::from_ref(&*source)));
                table.setDelegate(Some(ProtocolObject::from_ref(&*source)));
                table.setTarget(Some(&source));
                table.setAction(None);
                table.setDoubleAction(Some(sel!(open:)));
            }
            source
        });
        let source = source.read(cx).clone();
        let titles = [tr!("Name"), tr!("Date modified"), tr!("Size"), tr!("Owner")];
        for (column, title) in table.tableColumns().iter().zip(titles) {
            if column.title().to_string() != title.as_ref() {
                column.setTitle(&NSString::from_str(&title));
            }
        }
        let held = source.ivars();
        let (takes_keys, wanted, sorted) = (self.takes_keys, self.selected.clone(), self.order);
        native.label(&self.place);
        let before = held.list.replace(self);
        let (has_moved, has_changed) = {
            let list = held.list.borrow();
            (list.place != before.place, !Rc::ptr_eq(&list.entries, &before.entries))
        };
        if has_changed {
            held.writers.take();
            source.change(|| table.reloadData());
        }
        if held.pending.get() == 0 && order(table) != Some(sorted) {
            source.change(|| table.setSortDescriptors(&NSArray::from_retained_slice(&[descriptor(sorted)])));
        }
        if has_moved {
            table.scrollRowToVisible(0);
        }
        if (has_changed || held.pending.get() == 0) && rows(&table.selectedRowIndexes()) != wanted {
            let set = NSMutableIndexSet::new();
            wanted.into_iter().for_each(|row| set.addIndex(row));
            source.change(|| table.selectRowIndexes_byExtendingSelection(&set, false));
        }
        if takes_keys {
            native.focus(window, cx);
        }
        native.fill(cx)
    }
}

/// As Finder does, in the language of the user: a number counts for its value.
pub fn sort_by_name(entries: &mut [FileEntry]) {
    // Those that are the same for Finder are always in the same order.
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<_> = entries.iter().map(|e| NSString::from_str(&e.name)).collect();
    // Not with the sort of Rust: with some names this comparison contradicts itself, and it would panic.
    // SAFETY: the method compares a string with another.
    let sorted =
        unsafe { NSArray::from_retained_slice(&names).sortedArrayUsingSelector(sel!(localizedStandardCompare:)) };
    let places: HashMap<String, usize> =
        sorted.iter().enumerate().map(|(place, name)| (name.to_string(), place)).collect();
    entries.sort_by_key(|e| places.get(&e.name).copied());
}
