//! Folders that only this user can read and change.

use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path, process::Command, time::Duration};

use windows::{
    Win32::{
        Foundation::{HANDLE, HLOCAL, LocalFree},
        Security::{
            ACL,
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
                ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1,
                SE_FILE_OBJECT, SetNamedSecurityInfoW,
            },
            DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, GetTokenInformation,
            OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TOKEN_QUERY,
            TOKEN_USER, TokenUser,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    },
    core::{BOOL, HSTRING, Owned, PCWSTR, PWSTR, Result},
};

use crate::process;

/// Written once the content of a folder is private too. Believed only in a
/// folder that is private, where nobody else can have put it since.
const MARKER: &str = ".private";

/// Leaves a folder and all it holds to this user, SYSTEM and the administrators.
pub fn protect(dir: &Path) -> std::result::Result<(), String> {
    let failed = |e: &dyn ToString| e.to_string();
    let marker = dir.join(MARKER);
    let user = user().map_err(|e| failed(&e))?;
    let wanted = Descriptor::parse(&format!("O:{user}D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"))
        .map_err(|e| failed(&e))?;
    let is_private = || Ok::<_, windows::core::Error>(Descriptor::of(dir)?.text()? == wanted.text()?);
    if is_private().map_err(|e| failed(&e))? && marker.exists() {
        return Ok(());
    }
    if marker.exists() {
        std::fs::remove_file(&marker).map_err(|e| failed(&e))?;
    }
    wanted.apply(dir).map_err(|e| failed(&e))?;
    if std::fs::read_dir(dir).map_err(|e| failed(&e))?.next().is_some() {
        // What is inside may have an owner and permissions of its own.
        let user = format!("*{user}");
        icacls(dir, &["/setowner", &user])?;
        icacls(dir, &["/reset"])?;
    }
    if !is_private().map_err(|e| failed(&e))? {
        return Err("its permissions did not change".into());
    }
    std::fs::write(marker, "").map_err(|e| failed(&e))
}

/// Changes all that is in a folder, links themselves and not where they lead.
fn icacls(dir: &Path, change: &[&str]) -> std::result::Result<(), String> {
    let system = std::env::var_os("SystemRoot").ok_or("SystemRoot is not set")?;
    let mut command = Command::new(Path::new(&system).join(r"System32\icacls.exe"));
    command.arg(dir.join("*")).args(change).args(["/T", "/L", "/Q"]);
    let output = process::run(&mut command, Duration::from_secs(120)).map_err(|e| e.to_string())?;
    if output.success() { Ok(()) } else { Err(output.stderr.trim().to_string()) }
}

/// The identifier of the user of this process.
fn user() -> Result<String> {
    // Aligned as the structure that goes at its start; a SID has at most 68 bytes.
    let mut buffer = [0u64; 16];
    let mut length = 0;
    let mut text = PWSTR::null();
    // SAFETY: the buffer is as long as stated, and its start is a TOKEN_USER once the call succeeds.
    unsafe {
        let mut token = Owned::new(HANDLE::default());
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut *token)?;
        let target = buffer.as_mut_ptr().cast::<c_void>();
        let size = size_of_val(&buffer) as u32;
        GetTokenInformation(*token, TokenUser, Some(target), size, &mut length)?;
        ConvertSidToStringSidW((*target.cast::<TOKEN_USER>()).User.Sid, &mut text)?;
    }
    Ok(take(text))
}

/// Copies a text of Windows and frees it.
fn take(text: PWSTR) -> String {
    // SAFETY: only for texts that Windows has just allocated with LocalAlloc.
    unsafe {
        let copy = String::from_utf16_lossy(text.as_wide());
        LocalFree(Some(HLOCAL(text.as_ptr().cast())));
        copy
    }
}

/// An owner and a list of permissions.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: both constructors get it from LocalAlloc.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

impl Descriptor {
    fn parse(text: &str) -> Result<Self> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the descriptor is only written.
        unsafe {
            let text = HSTRING::from(text);
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&text, SDDL_REVISION_1, &mut descriptor, None)?
        };
        Ok(Self(descriptor))
    }

    fn of(path: &Path) -> Result<Self> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let parts = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let path = wide(path);
        // SAFETY: the path ends with a zero, and the descriptor is only written.
        unsafe {
            let path = PCWSTR(path.as_ptr());
            GetNamedSecurityInfoW(path, SE_FILE_OBJECT, parts, None, None, None, None, &mut descriptor).ok()?
        };
        Ok(Self(descriptor))
    }

    fn text(&self) -> Result<String> {
        let mut text = PWSTR::null();
        let parts = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        // SAFETY: the descriptor is valid as long as `self`.
        unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(self.0, SDDL_REVISION_1, parts, &mut text, None)?
        };
        // Whether Windows has propagated it to the content does not matter here.
        Ok(take(text).replacen("D:PAI", "D:P", 1))
    }

    fn apply(&self, path: &Path) -> Result<()> {
        let (mut owner, mut list) = (PSID::default(), std::ptr::null_mut::<ACL>());
        let (mut present, mut default) = (BOOL::default(), BOOL::default());
        let parts = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
        let path = wide(path);
        // SAFETY: owner and list point inside the descriptor, which lives as long as `self`.
        unsafe {
            GetSecurityDescriptorOwner(self.0, &mut owner, &mut default)?;
            GetSecurityDescriptorDacl(self.0, &mut present, &mut list, &mut default)?;
            let path = PCWSTR(path.as_ptr());
            SetNamedSecurityInfoW(path, SE_FILE_OBJECT, parts, Some(owner), None, Some(list), None).ok()
        }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_accounts_lose_their_access() {
        let run = |path: &Path, arguments: &[&str]| {
            let output = Command::new("icacls").arg(path).args(arguments).output().unwrap();
            assert!(output.status.success());
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        let parent = tempfile::tempdir().unwrap();
        // The guests, by a number that is the same in every language.
        let guests = ["/grant", "*S-1-5-32-546:(OI)(CI)M"];
        run(parent.path(), &guests);
        let dir = parent.path().join("shellgate");
        let file = dir.join("deep").join("hosts.conf");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // Another account may have written the marker, and given itself access to a file.
        std::fs::write(dir.join(MARKER), "").unwrap();
        std::fs::write(&file, "old").unwrap();
        run(&file, &["/grant", "*S-1-5-32-546:M"]);
        let entries = |path: &Path| run(path, &[]).lines().filter(|l| l.contains(":(")).count();
        protect(&dir).unwrap();
        assert_eq!((entries(&dir), entries(&file)), (3, 3));
        std::fs::write(dir.join("new"), "").unwrap();
        assert_eq!(entries(&dir.join("new")), 3);
        // Someone with the right to do it opens the folder again.
        run(&dir, &guests);
        assert_eq!(entries(&file), 4);
        protect(&dir).unwrap();
        assert_eq!((entries(&dir), entries(&file)), (3, 3));
    }
}
