//! Files for other programs, through the clipboard and by dragging.
//!
//! The files of this Mac are offered as they are. The others are promises when they are dragged: they are copied when
//! a program takes them. The clipboard has no promises that Finder takes, so there they are copied first.

use std::{
    cell::RefCell,
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use block2::DynBlock;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::{
    NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource, NSEvent,
    NSEventModifierFlags, NSEventType, NSFilePromiseProvider, NSFilePromiseProviderDelegate, NSImage, NSPasteboard,
    NSPasteboardWriting,
};
use objc2_foundation::{
    NSArray, NSError, NSFileManager, NSOperationQueue, NSPoint, NSRect, NSSize, NSString, NSURL, ns_string,
};
use shellgate_core::FilesError;
use tempfile::TempDir;

/// The files that a program asked for.
pub struct Staged {
    /// Deleted when nobody needs them.
    dir: TempDir,
}

impl Staged {
    pub fn new(dir: TempDir) -> Result<Self, FilesError> {
        Ok(Self { dir })
    }
}

type Fetch = Box<dyn Fn() -> Option<Staged> + Send + Sync>;

/// What a program can take.
pub enum Offer {
    /// Of this Mac.
    Paths(Vec<PathBuf>),
    /// The names, whether they are directories, and how to have them on this Mac.
    Remote(Vec<(String, bool)>, Fetch),
}

#[derive(Debug)]
pub struct Error(&'static str);

impl Error {
    pub fn message(&self) -> String {
        self.0.into()
    }
}

thread_local! {
    /// The copies on the clipboard, until the next ones.
    static COPIED: RefCell<Option<Staged>> = const { RefCell::new(None) };
}

/// Puts files of this Mac on the clipboard. The number changes with the next program that uses it.
pub fn copy(paths: &[PathBuf]) -> Result<u32, Error> {
    let urls: Vec<_> = paths.iter().map(|p| ProtocolObject::from_retained(url(p))).collect();
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    if !board.writeObjects(&NSArray::<ProtocolObject<dyn NSPasteboardWriting>>::from_retained_slice(&urls)) {
        return Err(Error("the clipboard did not take the files"));
    }
    Ok(clipboard_number())
}

/// Like [`copy`], for the copies of files of other systems.
pub fn copy_staged(staged: Staged) -> Result<u32, Error> {
    let found = std::fs::read_dir(staged.dir.path()).map_err(|_| Error("the copies are gone"))?;
    let number = copy(&found.flatten().map(|f| f.path()).collect::<Vec<_>>())?;
    COPIED.set(Some(staged));
    Ok(number)
}

pub fn clipboard_number() -> u32 {
    // Only compared with another one.
    NSPasteboard::generalPasteboard().changeCount() as u32
}

/// What macOS gives to a program for each of them, and whether it is a directory.
pub fn writers(offer: Offer) -> Vec<(Retained<ProtocolObject<dyn NSPasteboardWriting>>, bool)> {
    match offer {
        Offer::Paths(paths) => paths.iter().map(|p| (ProtocolObject::from_retained(url(p)), p.is_dir())).collect(),
        Offer::Remote(names, fetch) => {
            let source = Arc::new(Source { fetch, staged: Mutex::new(None) });
            let promise = |(name, is_dir): (String, bool)| {
                (ProtocolObject::from_retained(promise(name, is_dir, source.clone())), is_dir)
            };
            names.into_iter().map(promise).collect()
        }
    }
}

/// Gives the drag that is going on to macOS, which follows the mouse from here. The lists of AppKit drag by themselves.
#[cfg_attr(not(feature = "winui"), allow(dead_code))]
pub fn drag(offer: Offer) -> Result<(), Error> {
    let main = MainThreadMarker::new().ok_or(Error("not on the main thread"))?;
    let no_window = Error("there is no window to drag from");
    let window = NSApplication::sharedApplication(main).keyWindow().ok_or(no_window)?;
    let view = window.contentView().ok_or(Error("the window is empty"))?;
    let place = window.mouseLocationOutsideOfEventStream();
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::LeftMouseDragged,
        place,
        NSEventModifierFlags::empty(),
        0.0,
        window.windowNumber(),
        None,
        0,
        1,
        1.0,
    )
    .ok_or(Error("macOS did not start the drag"))?;
    let writers = writers(offer);
    let at = view.convertPoint_fromView(place, None);
    let frame = NSRect::new(NSPoint::new(at.x - 16.0, at.y - 16.0), NSSize::new(32.0, 32.0));
    let items: Vec<_> = writers
        .iter()
        .map(|(writer, is_dir)| {
            let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), writer);
            let image =
                NSImage::imageNamed(if *is_dir { ns_string!("NSFolder") } else { ns_string!("NSMultipleDocuments") });
            // SAFETY: an `NSImage` is one of the contents that it accepts.
            unsafe { item.setDraggingFrame_contents(frame, image.as_deref().map(|i| i.as_ref())) };
            item
        })
        .collect();
    let source = DragSource::new(main);
    view.beginDraggingSessionWithItems_event_source(
        &NSArray::from_retained_slice(&items),
        &event,
        ProtocolObject::from_ref(&*source),
    );
    // macOS does not say that it keeps it. There is one for the whole program.
    thread_local!(static SOURCE: RefCell<Option<Retained<DragSource>>> = const { RefCell::new(None) });
    SOURCE.set(Some(source));
    Ok(())
}

fn url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

define_class!(
    // SAFETY: `NSObject` has no requirements for its subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct DragSource;

    unsafe impl NSObjectProtocol for DragSource {}

    unsafe impl NSDraggingSource for DragSource {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn operations(&self, _: &NSDraggingSession, _: NSDraggingContext) -> NSDragOperation {
            NSDragOperation::Copy
        }
    }
);

impl DragSource {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(());
        // SAFETY: the initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }
}

/// The files of one drag. They are copied all together, when the first one is asked for.
struct Source {
    fetch: Fetch,
    staged: Mutex<Option<Staged>>,
}

impl Source {
    /// Moves one of the copies to where the program wants it.
    fn give(&self, name: &str, to: &NSURL) -> bool {
        let mut staged = self.staged.lock().unwrap_or_else(PoisonError::into_inner);
        if staged.as_ref().is_none_or(|s| !s.dir.path().join(name).exists()) {
            *staged = (self.fetch)();
        }
        let Some(staged) = staged.as_ref() else { return false };
        // It also works between two disks.
        NSFileManager::defaultManager().moveItemAtURL_toURL_error(&url(&staged.dir.path().join(name)), to).is_ok()
    }
}

struct Promise {
    name: String,
    source: Arc<Source>,
    queue: Retained<NSOperationQueue>,
}

define_class!(
    // SAFETY: `NSObject` has no requirements for its subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = Promise]
    struct PromiseDelegate;

    unsafe impl NSObjectProtocol for PromiseDelegate {}

    unsafe impl NSFilePromiseProviderDelegate for PromiseDelegate {
        #[unsafe(method_id(filePromiseProvider:fileNameForType:))]
        fn name(&self, _: &NSFilePromiseProvider, _: &NSString) -> Retained<NSString> {
            NSString::from_str(&self.ivars().name)
        }

        #[unsafe(method(filePromiseProvider:writePromiseToURL:completionHandler:))]
        fn write(&self, _: &NSFilePromiseProvider, to: &NSURL, done: &DynBlock<dyn Fn(*mut NSError)>) {
            let Promise { name, source, .. } = self.ivars();
            if source.give(name, to) {
                return done.call((std::ptr::null_mut(),));
            }
            // The row of the transfer says why.
            let error = NSError::new(1, ns_string!("shellgate"));
            done.call((Retained::as_ptr(&error).cast_mut(),));
        }

        /// Not the one of the interface, which copies the files in the meantime.
        #[unsafe(method_id(operationQueueForFilePromiseProvider:))]
        fn queue(&self, _: &NSFilePromiseProvider) -> Retained<NSOperationQueue> {
            self.ivars().queue.clone()
        }
    }
);

fn promise(name: String, is_dir: bool, source: Arc<Source>) -> Retained<NSFilePromiseProvider> {
    let kind = if is_dir { ns_string!("public.folder") } else { ns_string!("public.data") };
    // Only the last component: it becomes a file name.
    let name = Path::new(&name).file_name().unwrap_or(OsStr::new("file")).to_string_lossy().into_owned();
    let this = PromiseDelegate::alloc().set_ivars(Promise { name, source, queue: NSOperationQueue::new() });
    // SAFETY: the initializer of `NSObject`.
    let delegate: Retained<PromiseDelegate> = unsafe { msg_send![super(this), init] };
    let provider = NSFilePromiseProvider::initWithFileType_delegate(
        NSFilePromiseProvider::alloc(),
        kind,
        ProtocolObject::from_ref(&*delegate),
    );
    // The delegate is a weak reference: this one keeps it as long as the promise.
    // SAFETY: any object can go here.
    unsafe { provider.setUserInfo(Some(&delegate)) };
    provider
}
