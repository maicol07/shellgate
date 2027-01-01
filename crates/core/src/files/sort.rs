//! The names of files in the order of Finder and Explorer, in the language of the user: a number counts for its value.

use super::FileEntry;

#[cfg(target_os = "macos")]
pub fn sort_by_name(entries: &mut [FileEntry]) {
    use std::collections::HashMap;

    use objc2::{rc::autoreleasepool, sel};
    use objc2_foundation::{NSArray, NSString};

    // Those that are the same for Finder are always in the same order.
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    // The threads that read the directories have no pool of their own.
    let places: HashMap<String, usize> = autoreleasepool(|_| {
        let names: Vec<_> = entries.iter().map(|e| NSString::from_str(&e.name)).collect();
        // Not with the sort of Rust: with some names this comparison contradicts itself, and it would panic.
        // SAFETY: the method compares a string with another.
        let sorted =
            unsafe { NSArray::from_retained_slice(&names).sortedArrayUsingSelector(sel!(localizedStandardCompare:)) };
        sorted.iter().enumerate().map(|(place, name)| (name.to_string(), place)).collect()
    });
    entries.sort_by_key(|e| places.get(&e.name).copied());
}

#[cfg(windows)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FileKind;

    fn file(name: &str) -> FileEntry {
        let name = name.into();
        FileEntry { name, kind: FileKind::File, link: false, size: 0, modified: None, owner: String::new() }
    }

    /// As Finder and Explorer do.
    #[test]
    fn numbers_in_names_are_in_order() {
        let mut entries: Vec<_> = ["item-10", "Item-2", "item-1", "été", "zoo"].map(file).into();
        sort_by_name(&mut entries);
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["été", "item-1", "Item-2", "item-10", "zoo"]);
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
        sort_by_name(&mut entries);
        let once = entries.clone();
        entries.reverse();
        sort_by_name(&mut entries);
        assert!(entries == once, "the order depends on the one before");
    }
}
