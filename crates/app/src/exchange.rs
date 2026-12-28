//! Files for other programs, through the clipboard and by dragging.
//!
//! GPUI receives files, but on Windows it does not offer any. The files of this
//! PC are offered as they are. The others are copied when a program takes them:
//! until then it only knows their names.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use shellgate_core::FilesError;
use tempfile::TempDir;
use windows::{
    Win32::{
        Foundation::{
            COLORREF, DATA_S_SAMEFORMATETC, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
            DV_E_FORMATETC, DV_E_LINDEX, E_ABORT, E_NOTIMPL, GlobalFree, HGLOBAL, OLE_E_ADVISENOTSUPPORTED, POINT,
            S_OK, SIZE,
        },
        Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW},
        Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoIncrementMTAUsage, CoInitializeEx,
                CoTaskMemFree, CoUninitialize, DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IBindCtx,
                IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, STGM_READ, STGM_SHARE_DENY_WRITE,
                STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL, TYMED_ISTREAM,
            },
            DataExchange::{GetClipboardSequenceNumber, RegisterClipboardFormatW},
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, IDropSource, IDropSource_Impl, OleSetClipboard, ReleaseStgMedium,
            },
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
            Threading::GetCurrentProcessId,
        },
        UI::{
            Shell::{
                BHID_DataObject, CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, CLSID_DragDropHelper, Common::ITEMIDLIST,
                DROPFILES, FD_ATTRIBUTES, FD_FILESIZE, FD_PROGRESSUI, FILEDESCRIPTORW, IDataObjectAsyncCapability,
                IDataObjectAsyncCapability_Impl, IDragSourceHelper, ILCreateFromPathW,
                SHCreateShellItemArrayFromIDLists, SHCreateStdEnumFmtEtc, SHCreateStreamOnFileEx, SHDRAGIMAGE,
                SHDoDragDrop, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
            },
            WindowsAndMessaging::{
                DestroyIcon, GetCursorPos, GetIconInfo, GetWindowThreadProcessId, ICONINFO, WindowFromPoint,
            },
        },
    },
    core::{AgileReference, BOOL, Error, HRESULT, HSTRING, PCWSTR, Ref, Result, implement},
};

/// Of `FILEDESCRIPTORW`, with the zero at the end.
const NAME_LENGTH: usize = 260;

/// The files that a program asked for.
pub struct Staged {
    /// Deleted when the program has finished.
    _dir: TempDir,
    files: Vec<Offered>,
}

struct Offered {
    /// Relative, with `\`.
    name: String,
    path: PathBuf,
    is_dir: bool,
    size: u64,
}

/// Where the copies for other programs are.
fn staging() -> PathBuf {
    std::env::temp_dir().join("shellgate")
}

pub fn staging_dir() -> std::io::Result<TempDir> {
    std::fs::create_dir_all(staging())?;
    tempfile::tempdir_in(staging())
}

/// Deletes what a program closed halfway has left. Another window may be using the recent ones.
pub fn tidy() {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    for found in std::fs::read_dir(staging()).into_iter().flatten().flatten() {
        let modified = found.metadata().and_then(|m| m.modified());
        if modified.is_ok_and(|m| m.elapsed().is_ok_and(|age| age > DAY)) {
            // It is only a copy: the next time will do.
            let _ = std::fs::remove_dir_all(found.path());
        }
    }
}

impl Staged {
    pub fn new(dir: TempDir) -> std::result::Result<Self, FilesError> {
        let local = |path: &PathBuf, source| FilesError::Local { path: path.to_string_lossy().into(), source };
        let mut files = Vec::new();
        let mut waiting = vec![(dir.path().to_path_buf(), String::new())];
        while let Some((path, name)) = waiting.pop() {
            for found in std::fs::read_dir(&path).map_err(|e| local(&path, e))? {
                let found = found.map_err(|e| local(&path, e))?;
                let metadata = found.metadata().map_err(|e| local(&path, e))?;
                let name = format!("{name}{}", found.file_name().to_string_lossy());
                if name.encode_utf16().count() >= NAME_LENGTH {
                    return Err(FilesError::Unsupported("paths longer than 259 characters"));
                }
                if metadata.is_dir() {
                    waiting.push((found.path(), format!("{name}\\")));
                }
                files.push(Offered { name, path: found.path(), is_dir: metadata.is_dir(), size: metadata.len() });
            }
        }
        // A directory comes before what it contains.
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self { _dir: dir, files })
    }
}

/// What a program can take.
pub enum Offer {
    /// Of this PC.
    Paths(Vec<PathBuf>),
    /// The names, whether they are directories, and how to have them on this PC.
    Remote(Vec<(String, bool)>, Box<dyn Fn() -> Option<Staged> + Send + Sync>),
}

/// Puts the files on the clipboard. The number changes with the next program that uses it.
///
/// It must not run while GPUI is updating something: Windows may call the window back.
pub fn copy(offer: Offer) -> Result<u32> {
    let object = data_object(offer, Arc::new(AtomicBool::new(true)))?;
    unsafe {
        OleSetClipboard(&object)?;
        Ok(GetClipboardSequenceNumber())
    }
}

pub fn clipboard_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Follows the mouse until the button is released. Same rule as for [`copy`].
pub fn drag(offer: Offer) -> Result<()> {
    let dropped = Arc::new(AtomicBool::new(false));
    // Windows makes its own for the files of this PC.
    let first = if let Offer::Remote(names, _) = &offer { names.first().cloned() } else { None };
    let object = data_object(offer, dropped.clone())?;
    if let Some((name, is_dir)) = first {
        // Without it there is an empty square.
        let _ = add_picture(&object, &name, is_dir);
    }
    let source: IDropSource = Source { dropped }.into();
    unsafe { SHDoDragDrop(None, &object, &source, DROPEFFECT_COPY) }.map(|_| ())
}

/// The icon that Explorer would show for a file with this name.
fn add_picture(object: &IDataObject, name: &str, is_dir: bool) -> Result<()> {
    let attributes = if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    let (mut info, mut icon) = (SHFILEINFOW::default(), ICONINFO::default());
    let flags = SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES;
    unsafe {
        let size = size_of_val(&info) as u32;
        if SHGetFileInfoW(&HSTRING::from(name), attributes, Some(&mut info), size, flags) == 0 {
            return Err(Error::from_thread());
        }
        let read = GetIconInfo(info.hIcon, &mut icon);
        let _ = DestroyIcon(info.hIcon);
        read?;
        let _ = DeleteObject(icon.hbmMask.into());
        let mut bitmap = BITMAP::default();
        let size = size_of_val(&bitmap) as i32;
        GetObjectW(icon.hbmColor.into(), size, Some((&raw mut bitmap).cast()));
        let picture = SHDRAGIMAGE {
            sizeDragImage: SIZE { cx: bitmap.bmWidth, cy: bitmap.bmHeight },
            ptOffset: POINT { x: bitmap.bmWidth / 2, y: bitmap.bmHeight },
            hbmpDragImage: icon.hbmColor,
            crColorKey: COLORREF(u32::MAX),
        };
        let helper: Result<IDragSourceHelper> = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER);
        let added = helper.and_then(|h| h.InitializeFromBitmap(&picture, object));
        // Otherwise it belongs to Windows.
        if added.is_err() {
            let _ = DeleteObject(icon.hbmColor.into());
        }
        added
    }
}

fn data_object(offer: Offer, dropped: Arc<AtomicBool>) -> Result<IDataObject> {
    let (names, fetch) = match offer {
        Offer::Paths(paths) => return shell_object(&paths),
        Offer::Remote(names, fetch) => (names, fetch),
    };
    // It lives outside the thread of the window, which would stop while a program reads.
    let made = thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        // The object outlives this thread.
        CoIncrementMTAUsage()?;
        let object: IDataObject =
            Remote { names, fetch, dropped, staged: Mutex::default(), kept: Mutex::default() }.into();
        let reference = AgileReference::new(&object);
        drop(object);
        CoUninitialize();
        reference
    });
    made.join().expect("making an object does not panic")?.resolve()
}

/// The same object that Explorer would offer.
fn shell_object(paths: &[PathBuf]) -> Result<IDataObject> {
    unsafe {
        let ids: Vec<*mut ITEMIDLIST> = paths.iter().map(|p| ILCreateFromPathW(&HSTRING::from(p.as_path()))).collect();
        let known: Vec<*const ITEMIDLIST> = ids.iter().filter(|i| !i.is_null()).map(|i| i.cast_const()).collect();
        let object =
            SHCreateShellItemArrayFromIDLists(&known).and_then(|array| array.BindToHandler(None, &BHID_DataObject));
        ids.iter().for_each(|id| CoTaskMemFree(Some(id.cast_const().cast())));
        object
    }
}

#[implement(IDropSource)]
struct Source {
    dropped: Arc<AtomicBool>,
}

#[allow(non_snake_case)]
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.contains(MK_LBUTTON) {
            S_OK
        } else {
            self.dropped.store(true, Ordering::Relaxed);
            DRAGDROP_S_DROP
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[implement(IDataObject, IDataObjectAsyncCapability, Agile = false)]
struct Remote {
    names: Vec<(String, bool)>,
    fetch: Box<dyn Fn() -> Option<Staged> + Send + Sync>,
    /// Before that, a program that the mouse only passes over must not start a copy.
    dropped: Arc<AtomicBool>,
    /// `Some(None)` after a failure: Explorer asks again, and what the user stopped would start over.
    staged: Mutex<Option<Option<Arc<Staged>>>>,
    /// What Windows adds, such as the picture next to the mouse.
    kept: Mutex<Vec<Kept>>,
}

struct Kept(FORMATETC, STGMEDIUM);

// Only the threads of the same apartment use it.
unsafe impl Send for Kept {}

impl Drop for Kept {
    fn drop(&mut self) {
        unsafe { ReleaseStgMedium(&mut self.1) }
    }
}

impl Remote {
    fn staged(&self) -> Result<Arc<Staged>> {
        // The others wait for the same copy.
        let mut staged = self.staged.lock().unwrap_or_else(PoisonError::into_inner);
        let staged = staged.get_or_insert_with(|| (self.fetch)().map(Arc::new));
        // The window shows why there is nothing.
        staged.clone().ok_or_else(|| Error::from_hresult(E_ABORT))
    }

    fn descriptors(&self) -> Result<STGMEDIUM> {
        let descriptor = |name: &str, is_dir: bool, size: Option<u64>| {
            let mut out = FILEDESCRIPTORW {
                dwFlags: (FD_ATTRIBUTES.0 | FD_PROGRESSUI.0) as u32,
                dwFileAttributes: if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL }.0,
                ..Default::default()
            };
            if let Some(size) = size.filter(|_| !is_dir) {
                out.dwFlags |= FD_FILESIZE.0 as u32;
                (out.nFileSizeHigh, out.nFileSizeLow) = ((size >> 32) as u32, size as u32);
            }
            let mut wide = [0; NAME_LENGTH];
            wide.iter_mut().take(NAME_LENGTH - 1).zip(name.encode_utf16()).for_each(|(to, from)| *to = from);
            out.cFileName = wide;
            out
        };
        let all: Vec<FILEDESCRIPTORW> = if self.dropped.load(Ordering::Relaxed) {
            self.staged()?.files.iter().map(|f| descriptor(&f.name, f.is_dir, Some(f.size))).collect()
        } else {
            self.names.iter().map(|(name, is_dir)| descriptor(name, *is_dir, None)).collect()
        };
        let mut bytes = (all.len() as u32).to_ne_bytes().to_vec();
        for descriptor in &all {
            // Plain data without padding.
            let raw =
                unsafe { std::slice::from_raw_parts((&raw const *descriptor).cast::<u8>(), size_of_val(descriptor)) };
            bytes.extend_from_slice(raw);
        }
        global(&bytes)
    }

    fn contents(&self, index: i32) -> Result<STGMEDIUM> {
        let staged = self.staged()?;
        let file = usize::try_from(index).ok().and_then(|i| staged.files.get(i)).filter(|f| !f.is_dir);
        let path = HSTRING::from(file.ok_or(DV_E_LINDEX)?.path.as_path());
        let mode = (STGM_READ | STGM_SHARE_DENY_WRITE).0;
        let stream = unsafe { SHCreateStreamOnFileEx(&path, mode, FILE_ATTRIBUTE_NORMAL.0, false, None)? };
        Ok(STGMEDIUM {
            tymed: TYMED_ISTREAM.0 as u32,
            u: STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new(Some(stream)) },
            ..Default::default()
        })
    }
}

#[allow(non_snake_case)]
impl IDataObject_Impl for Remote_Impl {
    fn GetData(&self, format: *const FORMATETC) -> Result<STGMEDIUM> {
        let format = unsafe { &*format };
        let [descriptors, contents] = formats();
        match format.cfFormat {
            f if f == descriptors.cfFormat => self.descriptors(),
            f if f == contents.cfFormat => self.contents(format.lindex),
            f if f == CF_HDROP.0 && over_this_program() => global(&own_drop()),
            f => {
                let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
                let found = kept.iter().find(|k| k.0.cfFormat == f && k.0.tymed & format.tymed != 0);
                duplicate(&found.ok_or(DV_E_FORMATETC)?.1)
            }
        }
    }

    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        let format = unsafe { &*format };
        let is_kept = || {
            let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            kept.iter().any(|k| k.0.cfFormat == format.cfFormat)
        };
        let known = formats().iter().any(|f| f.cfFormat == format.cfFormat)
            || (format.cfFormat == CF_HDROP.0 && over_this_program())
            || is_kept();
        if known { S_OK } else { DV_E_FORMATETC }
    }

    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        unsafe { (*out).ptd = std::ptr::null_mut() };
        DATA_S_SAMEFORMATETC
    }

    fn SetData(&self, format: *const FORMATETC, medium: *const STGMEDIUM, release: BOOL) -> Result<()> {
        // Otherwise the medium remains of the caller.
        if !release.as_bool() {
            return Err(E_NOTIMPL.into());
        }
        let new = unsafe { Kept(*format, std::ptr::read(medium)) };
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let old = kept.iter().position(|k| k.0.cfFormat == new.0.cfFormat).map(|i| kept.swap_remove(i));
        kept.push(new);
        // Releasing it may call the program that made it, which must not find the lock.
        drop(kept);
        drop(old);
        Ok(())
    }

    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        unsafe { SHCreateStdEnumFmtEtc(&formats()) }
    }

    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

/// Lets Explorer read in the background, so that dropping ends at once.
#[allow(non_snake_case)]
impl IDataObjectAsyncCapability_Impl for Remote_Impl {
    fn SetAsyncMode(&self, _: BOOL) -> Result<()> {
        Ok(())
    }

    fn GetAsyncMode(&self) -> Result<BOOL> {
        Ok(true.into())
    }

    fn StartOperation(&self, _: Ref<IBindCtx>) -> Result<()> {
        Ok(())
    }

    fn InOperation(&self) -> Result<BOOL> {
        Ok(self.staged.try_lock().map_or(true, |s| s.is_some()).into())
    }

    fn EndOperation(&self, _: HRESULT, _: Ref<IBindCtx>, _: u32) -> Result<()> {
        // Pasting again gives the files as they are then.
        *self.staged.lock().unwrap_or_else(PoisonError::into_inner) = None;
        Ok(())
    }
}

fn formats() -> [FORMATETC; 2] {
    let format = |name: PCWSTR, tymed: i32| FORMATETC {
        cfFormat: unsafe { RegisterClipboardFormatW(name) } as u16,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: tymed as u32,
    };
    [format(CFSTR_FILEDESCRIPTORW, TYMED_HGLOBAL.0), format(CFSTR_FILECONTENTS, TYMED_ISTREAM.0)]
}

fn over_this_program() -> bool {
    let (mut point, mut process) = (POINT::default(), 0);
    unsafe {
        let found = GetCursorPos(&mut point).is_ok();
        GetWindowThreadProcessId(WindowFromPoint(point), Some(&mut process));
        found && process == GetCurrentProcessId()
    }
}

/// GPUI only accepts paths. The window knows what it is dragging: this one is never read.
fn own_drop() -> Vec<u8> {
    let header = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let raw = unsafe { std::slice::from_raw_parts((&raw const header).cast::<u8>(), size_of_val(&header)) };
    let path = "shellgate\0\0".encode_utf16().flat_map(u16::to_ne_bytes);
    raw.iter().copied().chain(path).collect()
}

fn global(bytes: &[u8]) -> Result<STGMEDIUM> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let target = GlobalLock(memory);
        if target.is_null() {
            let error = Error::from_thread();
            let _ = GlobalFree(Some(memory));
            return Err(error);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast(), bytes.len());
        // It gives an error when nothing else holds the lock, which is the case.
        let _ = GlobalUnlock(memory);
        Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: memory }, ..Default::default() })
    }
}

fn duplicate(medium: &STGMEDIUM) -> Result<STGMEDIUM> {
    unsafe {
        match medium.tymed {
            t if t == TYMED_HGLOBAL.0 as u32 => {
                let memory: HGLOBAL = medium.u.hGlobal;
                let source = GlobalLock(memory);
                if source.is_null() {
                    return Err(Error::from_thread());
                }
                let size = windows::Win32::System::Memory::GlobalSize(memory);
                let copy = global(std::slice::from_raw_parts(source.cast(), size));
                let _ = GlobalUnlock(memory);
                copy
            }
            t if t == TYMED_ISTREAM.0 as u32 => Ok(STGMEDIUM {
                tymed: t,
                u: STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new((*medium.u.pstm).clone()) },
                ..Default::default()
            }),
            _ => Err(DV_E_FORMATETC.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads like another program: through COM, from its own thread.
    #[test]
    fn gives_the_files_only_after_the_drop() {
        let fetch = || {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("a").join("empty")).unwrap();
            std::fs::write(dir.path().join("a").join("è.txt"), "content").unwrap();
            Some(Staged::new(dir).unwrap())
        };
        let dropped = Arc::new(AtomicBool::new(false));
        unsafe { CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED).unwrap() };
        let offer = Offer::Remote(vec![("a".into(), true)], Box::new(fetch));
        let object = data_object(offer, dropped.clone()).unwrap();
        let names = || {
            let mut medium = unsafe { object.GetData(&formats()[0]).unwrap() };
            unsafe {
                let start = GlobalLock(medium.u.hGlobal).cast::<u8>();
                let count = start.cast::<u32>().read_unaligned() as usize;
                let first = start.add(4).cast::<FILEDESCRIPTORW>();
                let all: Vec<String> = (0..count)
                    .map(|i| {
                        let name = first.add(i).read_unaligned().cFileName;
                        String::from_utf16_lossy(&name).trim_end_matches('\0').to_string()
                    })
                    .collect();
                let _ = GlobalUnlock(medium.u.hGlobal);
                ReleaseStgMedium(&mut medium);
                all
            }
        };
        assert_eq!(names(), ["a"]);
        dropped.store(true, Ordering::Relaxed);
        assert_eq!(names(), ["a", r"a\empty", r"a\è.txt"]);

        let contents = |index| unsafe { object.GetData(&FORMATETC { lindex: index, ..formats()[1] }) };
        let mut medium = contents(2).unwrap();
        let mut read = [0u8; 16];
        let mut count = 0;
        unsafe {
            (*medium.u.pstm).as_ref().unwrap().Read(read.as_mut_ptr().cast(), 16, Some(&mut count)).unwrap();
            ReleaseStgMedium(&mut medium);
        }
        assert_eq!(&read[..count as usize], b"content");
        assert!(contents(1).is_err() && contents(3).is_err());
    }
}
