//! Directories that only the system and administrators can change.
//!
//! The daemon's settings say who is gated, and its runtime directory holds
//! the override, which opens the gate. Both live under `C:\ProgramData`,
//! where by default any user may make a directory and owns what they make.
//! So the daemon's directories are made with an access list of their own,
//! and one that is already there is used only if the system or the
//! Administrators group owns it: a directory an ordinary user made first
//! could be a link to somewhere else, or hold a file of their choosing.

use std::path::Path;

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, IsWellKnownSid,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;

use super::{SecurityDescriptor, identity, wide};

/// Who may do what in the daemon's directories, in the security descriptor
/// language: owned by the Administrators group; everything for the system
/// and for administrators; reading, and nothing else, for anyone logged in
/// (`0x1200a9` is read and execute, which for a directory is list and
/// traverse). `P` cuts off what `C:\ProgramData` would hand down, and `OICI`
/// hands this list down to everything made inside.
pub const DIRECTORY: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;AU)";

/// Who owns a file or a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    /// The owner's SID, as text.
    pub sid: String,
    /// It is the system or the Administrators group: only an administrator
    /// can have made it, or taken it over.
    pub trusted: bool,
}

/// A security descriptor read from an object, freed when dropped.
struct Read(PSECURITY_DESCRIPTOR);

impl Drop for Read {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the pointer came from GetNamedSecurityInfoW, which says to
        // free it with LocalFree; this is its only owner.
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn failed(code: u32) -> std::io::Error {
    std::io::Error::from_raw_os_error(code as i32)
}

/// Who owns `path`. A path that is not there is `NotFound`.
#[allow(unsafe_code)]
pub fn owner(path: &Path) -> std::io::Result<Owner> {
    let name = wide(&path.to_string_lossy());
    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated and alive for the call. `descriptor`
    // receives memory that `Read` then owns, and `owner` a pointer into it,
    // which is used only while `Read` is alive.
    unsafe {
        let status = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        );
        if status != ERROR_SUCCESS {
            return Err(failed(status));
        }
        let _descriptor = Read(descriptor);
        Ok(Owner {
            sid: identity::sid_text(owner)?,
            trusted: IsWellKnownSid(owner, WinLocalSystemSid) != 0
                || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0,
        })
    }
}

/// The owner and the access list of `path`, in the security descriptor
/// language: for showing, and for checking what [`directory`] did.
#[allow(unsafe_code)]
pub fn describe(path: &Path) -> std::io::Result<String> {
    let name = wide(&path.to_string_lossy());
    let wanted = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated and alive for the call. `descriptor`
    // receives memory that `Read` then owns. `text` receives a
    // NUL-terminated string the function allocated, which is read up to its
    // NUL and then freed with LocalFree, as its documentation says to.
    unsafe {
        let status = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            wanted,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        );
        if status != ERROR_SUCCESS {
            return Err(failed(status));
        }
        let descriptor = Read(descriptor);
        if ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor.0,
            SDDL_REVISION_1,
            wanted,
            &mut text,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let mut length = 0;
        while *text.add(length) != 0 {
            length += 1;
        }
        let string = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Ok(string)
    }
}

/// Replaces the access list of `name` with `descriptor`'s, cut off from
/// its parent's.
#[allow(unsafe_code)]
fn set_access(name: &[u16], descriptor: &SecurityDescriptor) -> std::io::Result<()> {
    let mut present = 0;
    let mut defaulted = 0;
    let mut list: *mut ACL = std::ptr::null_mut();
    // SAFETY: `descriptor` is a valid descriptor that outlives both calls;
    // `list` receives a pointer into it. `name` is NUL-terminated and alive
    // for the call, and the owner, group and audit list are not touched, so
    // null is what the function takes for them.
    unsafe {
        if GetSecurityDescriptorDacl(descriptor.raw(), &mut present, &mut list, &mut defaulted) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        if present == 0 || list.is_null() {
            // No list at all would mean everyone may do everything.
            return Err(std::io::Error::other("the access list is missing"));
        }
        let status = SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            list,
            std::ptr::null(),
        );
        if status != ERROR_SUCCESS {
            return Err(failed(status));
        }
    }
    Ok(())
}

/// Makes `path` a directory that only the system and administrators can
/// change, and anyone logged in can read. Its parent must exist.
///
/// One that is already there keeps its contents and gets the access list,
/// but only if the system or the Administrators group owns it. Anything
/// else is an error that names the owner, and the directory is left alone.
/// Needs an administrator's rights.
#[allow(unsafe_code)]
pub fn directory(path: &Path) -> std::io::Result<()> {
    let descriptor = SecurityDescriptor::parse(DIRECTORY)?;
    let name = wide(&path.to_string_lossy());
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.raw(),
        bInheritHandle: 0,
    };
    // SAFETY: `name` is NUL-terminated, and it, the attributes and the
    // descriptor they point at are alive for the call.
    if unsafe { CreateDirectoryW(name.as_ptr(), &attributes) } != 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() != Some(ERROR_ALREADY_EXISTS as i32) {
        return Err(error);
    }
    if !path.is_dir() {
        return Err(std::io::Error::other("it is there, and not a directory"));
    }
    let owner = owner(path)?;
    if !owner.trusted {
        return Err(std::io::Error::other(format!(
            "it is already there and belongs to {}, not to the system or the Administrators group, so an ordinary user may have made it and chosen what is in it. Look at what it holds, remove it, and try again",
            owner.sid
        )));
    }
    set_access(&name, &descriptor)
}

/// Whether `path` is safe to read settings or an override from: it is not
/// there (`None`), or the system or the Administrators group owns it.
pub fn trusted(path: &Path) -> std::io::Result<Option<Owner>> {
    match owner(path) {
        Ok(owner) => Ok(Some(owner)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The entries of an access list in the security descriptor language, each
/// as its fields: `(A;OICI;FA;;;SY)` is `["A", "OICI", "FA", "", "", "SY"]`.
#[cfg(test)]
fn entries(sddl: &str) -> Vec<Vec<String>> {
    let Some((_, list)) = sddl.split_once("D:") else {
        return Vec::new();
    };
    list.split('(')
        .skip(1)
        .filter_map(|entry| entry.split_once(')'))
        .map(|(fields, _)| fields.split(';').map(str::to_string).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::windows::process;

    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("desk-gate-secure-{}-{name}", std::process::id()))
    }

    /// Removes the directory when the test ends, passed or failed.
    struct Tidy(std::path::PathBuf);

    impl Drop for Tidy {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn elevated(test: &str) -> bool {
        if identity::elevated().unwrap_or(false) {
            return true;
        }
        assert!(
            std::env::var_os("DESK_GATE_TEST_WFP").is_none_or(|v| v != "required"),
            "{test}: making a directory for administrators needs an elevated process"
        );
        crate::skipped(test, "needs an elevated process");
        false
    }

    #[test]
    fn an_access_list_reads_as_its_entries() {
        assert_eq!(
            entries("O:BAD:PAI(A;OICI;FA;;;SY)(A;;0x1200a9;;;AU)"),
            [
                ["A", "OICI", "FA", "", "", "SY"],
                ["A", "", "0x1200a9", "", "", "AU"]
            ]
        );
        assert!(entries("O:BA").is_empty());
    }

    /// What the directory's access list must be, read back from Windows:
    /// cut off from its parent, and exactly the three entries.
    fn assert_is_the_daemons(path: &Path) {
        let read = describe(path).unwrap();
        eprintln!("NOTE {} reads back as {read}", path.display());
        assert!(read.starts_with("O:BA"), "{read}");
        let flags = read
            .split_once("D:")
            .and_then(|(_, list)| list.split_once('('))
            .map(|(flags, _)| flags.to_string())
            .unwrap();
        assert!(flags.contains('P'), "not cut off from its parent: {read}");
        let entries = entries(&read);
        assert_eq!(entries.len(), 3, "{read}");
        assert_eq!(entries[0], ["A", "OICI", "FA", "", "", "SY"], "{read}");
        assert_eq!(entries[1], ["A", "OICI", "FA", "", "", "BA"], "{read}");
        assert_eq!(entries[2][0], "A", "{read}");
        assert_eq!(entries[2][1], "OICI", "{read}");
        // Read and execute, however Windows spells it today.
        assert!(
            ["0x1200a9", "FRFX"].contains(&entries[2][2].as_str()),
            "{read}"
        );
        assert_eq!(entries[2][5], "AU", "{read}");
    }

    #[test]
    fn a_directory_made_here_is_the_administrators_alone_to_change() {
        let test = "a_directory_made_here_is_the_administrators_alone_to_change";
        if !elevated(test) {
            return;
        }
        let dir = scratch("new");
        let _tidy = Tidy(dir.clone());
        directory(&dir).unwrap();
        assert_is_the_daemons(&dir);
        assert!(owner(&dir).unwrap().trusted);
        // What is made inside gets the same list, handed down.
        std::fs::write(dir.join("override"), "allow 0\n").unwrap();
        std::fs::create_dir(dir.join("run")).unwrap();
        let inside = describe(&dir.join("override")).unwrap();
        eprintln!("NOTE a file inside reads back as {inside}");
        let inside = entries(&inside);
        assert_eq!(inside.len(), 3, "{inside:?}");
        assert!(inside.iter().all(|entry| entry[1].contains("ID")));
        assert_eq!(inside[2][5], "AU");
        // Asking again changes nothing and is not an error.
        directory(&dir).unwrap();
        assert_is_the_daemons(&dir);
        assert_eq!(
            std::fs::read_to_string(dir.join("override")).unwrap(),
            "allow 0\n"
        );
    }

    #[test]
    fn a_directory_that_was_there_is_taken_only_from_an_administrator() {
        let test = "a_directory_that_was_there_is_taken_only_from_an_administrator";
        if !elevated(test) {
            return;
        }
        let dir = scratch("old");
        let _tidy = Tidy(dir.clone());
        // Made the ordinary way, it has whatever list its parent hands down,
        // and its owner depends on the machine: the Administrators group
        // for an elevated process under User Account Control, the user
        // without it.
        std::fs::create_dir(&dir).unwrap();
        let before = describe(&dir).unwrap();
        let owner = owner(&dir).unwrap();
        eprintln!(
            "NOTE a directory made by this process belongs to {} (trusted: {}) and reads back as {before}",
            owner.sid, owner.trusted
        );
        if owner.trusted {
            directory(&dir).unwrap();
            assert_is_the_daemons(&dir);
        } else {
            let error = directory(&dir).unwrap_err().to_string();
            assert!(error.contains(&owner.sid), "{error}");
            assert_eq!(describe(&dir).unwrap(), before, "it was changed anyway");
        }
        assert!(directory(&dir.join("absent").join("deeper")).is_err());
    }

    /// Not a test of its own: what
    /// `an_ordinary_user_can_read_the_directory_and_change_nothing_in_it`
    /// runs without an administrator's rights.
    #[test]
    #[ignore = "run by an_ordinary_user_can_read_the_directory_and_change_nothing_in_it"]
    fn child_tries_the_directory_as_an_ordinary_user() {
        let Some(dir) = std::env::var_os("DESK_GATE_TEST_SECURE_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        assert!(!identity::elevated().unwrap(), "the child is elevated");
        assert_eq!(
            std::fs::read_to_string(dir.join("override")).unwrap(),
            "block 0\n"
        );
        let denied = |result: std::io::Result<()>, what: &str| {
            let error = result.expect_err(what);
            assert_eq!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{what}: {error}"
            );
        };
        denied(
            std::fs::write(dir.join("override"), "allow 0\n"),
            "it replaced the override",
        );
        denied(
            std::fs::write(dir.join("planted"), "x"),
            "it made a file of its own",
        );
        denied(
            std::fs::remove_file(dir.join("override")),
            "it removed the override",
        );
        denied(
            std::fs::create_dir(dir.join("sub")),
            "it made a directory of its own",
        );
        denied(
            std::fs::rename(dir.join("override"), dir.join("moved")),
            "it renamed the override",
        );
    }

    /// The point of the access list, tried by a process that is this user
    /// without the Administrators group: it reads, and can change nothing.
    #[test]
    fn an_ordinary_user_can_read_the_directory_and_change_nothing_in_it() {
        let test = "an_ordinary_user_can_read_the_directory_and_change_nothing_in_it";
        if !elevated(test) {
            return;
        }
        let dir = scratch("guarded");
        let _tidy = Tidy(dir.clone());
        directory(&dir).unwrap();
        std::fs::write(dir.join("override"), "block 0\n").unwrap();
        let code = process::run_test_as_an_ordinary_user(
            "platform::windows::secure::tests::child_tries_the_directory_as_an_ordinary_user",
            &[("DESK_GATE_TEST_SECURE_DIR", &dir.to_string_lossy())],
        )
        .unwrap();
        assert_eq!(code, 0, "the ordinary user's side failed: see its output");
        assert_eq!(
            std::fs::read_to_string(dir.join("override")).unwrap(),
            "block 0\n"
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }
}
