//! Who is who on Windows, as the numbers the daemon's logic uses.
//!
//! The logic names users by a `u32` (a uid on Linux) and gives uid 0 the
//! right to override. Windows names accounts by SID and has no single
//! administrator account, so this module maps one to the other, and the
//! logic stays as it is:
//!
//! - 0 is any process that holds the Administrators group enabled in its
//!   token: an elevated administrator, or the system itself. A member of
//!   Administrators who has not elevated is an ordinary user here, as
//!   Windows treats them.
//! - Every other account gets a number of its own the first time its SID is
//!   seen, the same number for as long as this process lives. The numbers
//!   mean nothing outside the process and are never written down.
//!
//! - An administrator who is also the user at the desk is known by their
//!   own number, not as 0. The logic takes idle reports from the desk's user
//!   alone, and on a machine without User Account Control, or for the
//!   built-in Administrator, everything that user runs is elevated: as 0
//!   their agent would never be believed. They may still override, as the
//!   desk's user.
//!
//! The SID always comes from the system (a token, or an account lookup),
//! never from what a peer says about itself.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{
    CheckTokenMembership, CreateWellKnownSid, GetTokenInformation, LookupAccountNameW, PSID,
    TOKEN_QUERY, TOKEN_USER, TokenUser, WinBuiltinAdministratorsSid,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::{Handle, wide};

/// The number for whoever may do what root may do on Linux.
pub const ADMINISTRATOR: u32 = 0;

/// The first number handed to an ordinary account. Where it starts does not
/// matter; it is clear of 0 and reads like a uid in a log.
const FIRST: u32 = 1000;

static KNOWN: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();

/// The number for the account with this SID (`S-1-5-21-...`).
pub fn number(sid: &str) -> u32 {
    let mut known = KNOWN
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let next = FIRST + known.len() as u32;
    *known.entry(sid.to_string()).or_insert(next)
}

/// Bytes enough for any SID (`SECURITY_MAX_SID_SIZE` is 68), aligned for one.
type SidBuffer = [u64; 9];

/// The number of the user at the desk, as the daemon's session probe last
/// saw it; 0 for nobody, which is no account's number.
static DESK: AtomicU32 = AtomicU32::new(ADMINISTRATOR);

/// Tells this module who is at the desk. The daemon does, on every look at
/// the sessions; nothing else should.
pub fn at_the_desk(number: Option<u32>) {
    DESK.store(number.unwrap_or(ADMINISTRATOR), Ordering::Relaxed);
}

/// Whose token it is, and whether it has an administrator's rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Who {
    /// The account's own number, never 0.
    pub number: u32,
    /// The Administrators group is enabled in the token.
    pub administrator: bool,
}

impl Who {
    /// The number the daemon's logic knows this peer by, now: it changes
    /// with who is at the desk, so ask on every request.
    pub fn uid(self) -> u32 {
        self.uid_with(match DESK.load(Ordering::Relaxed) {
            ADMINISTRATOR => None,
            desk => Some(desk),
        })
    }

    fn uid_with(self, desk: Option<u32>) -> u32 {
        if self.administrator && desk != Some(self.number) {
            ADMINISTRATOR
        } else {
            self.number
        }
    }
}

/// A SID as text, the form everything else here uses.
#[allow(unsafe_code)]
pub(crate) fn sid_text(sid: PSID) -> std::io::Result<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: the callers pass a SID the system has just written into a
    // buffer that is still alive. `text` receives a NUL-terminated string
    // allocated by the function, which is read up to its NUL and then freed
    // with LocalFree, as its documentation says to.
    unsafe {
        if ConvertSidToStringSidW(sid, &mut text) == 0 {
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

/// Whether `token` has the Administrators group enabled. A null token means
/// the calling thread's own.
#[allow(unsafe_code)]
fn is_administrator(token: HANDLE) -> std::io::Result<bool> {
    let mut administrators: SidBuffer = [0; 9];
    let mut size = std::mem::size_of::<SidBuffer>() as u32;
    let mut member = 0;
    // SAFETY: `administrators` is writable for `size` bytes and large enough
    // for any SID; `member` is a live BOOL. `token` is null or an open
    // impersonation token, which is what CheckTokenMembership takes.
    unsafe {
        if CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            std::ptr::null_mut(),
            administrators.as_mut_ptr().cast(),
            &mut size,
        ) == 0
            || CheckTokenMembership(token, administrators.as_mut_ptr().cast(), &mut member) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(member != 0)
}

/// The SID of the user `token` belongs to.
#[allow(unsafe_code)]
fn token_sid(token: &Handle) -> std::io::Result<String> {
    // A TOKEN_USER and the SID it points at, which follows it in the buffer.
    let mut buffer = [0u64; 16];
    let mut written = 0;
    // SAFETY: `buffer` is writable for the size given and aligned for a
    // TOKEN_USER. On success the system has put a TOKEN_USER at its start
    // whose `Sid` points into the same buffer, which outlives the read.
    unsafe {
        if GetTokenInformation(
            token.raw(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &mut written,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        sid_text(user.User.Sid)
    }
}

/// The holder of an impersonation token, such as the one a named pipe gives
/// for its client.
pub(crate) fn of_impersonation_token(token: &Handle) -> std::io::Result<Who> {
    Ok(Who {
        number: number(&token_sid(token)?),
        administrator: is_administrator(token.raw())?,
    })
}

/// This process's own token, opened for `access`.
#[allow(unsafe_code)]
pub(crate) fn process_token_for(access: u32) -> std::io::Result<Handle> {
    let mut token = std::ptr::null_mut();
    // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no
    // closing; `token` receives a handle that `Handle` then owns.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), access, &mut token) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Handle::owned(token)
    }
}

fn process_token() -> std::io::Result<Handle> {
    process_token_for(TOKEN_QUERY)
}

/// Whether this process has an administrator's rights: started from an
/// elevated prompt, or by the system.
pub fn elevated() -> std::io::Result<bool> {
    is_administrator(std::ptr::null_mut())
}

/// Who this process runs as.
pub fn own_who() -> std::io::Result<Who> {
    Ok(Who {
        number: number(&token_sid(&process_token()?)?),
        administrator: elevated()?,
    })
}

/// The number the daemon would know this process by.
pub fn own() -> std::io::Result<u32> {
    own_who().map(Who::uid)
}

/// The SID of the account called `name` (`user`, or `DOMAIN\user`), or
/// `None` when there is no such account.
#[allow(unsafe_code)]
pub fn sid_of_account(name: &str) -> std::io::Result<Option<String>> {
    let name = wide(name);
    let mut sid: SidBuffer = [0; 9];
    let mut sid_size = std::mem::size_of::<SidBuffer>() as u32;
    // The domain the account was found in comes back too, wanted or not.
    let mut domain = [0u16; 256];
    let mut domain_length = domain.len() as u32;
    let mut kind = 0;
    // SAFETY: `name` is NUL-terminated and alive for the call; the SID and
    // domain buffers are writable for the sizes given, which the function
    // does not exceed (it fails with ERROR_INSUFFICIENT_BUFFER instead).
    let found = unsafe {
        LookupAccountNameW(
            std::ptr::null(),
            name.as_ptr(),
            sid.as_mut_ptr().cast(),
            &mut sid_size,
            domain.as_mut_ptr(),
            &mut domain_length,
            &mut kind,
        )
    };
    if found == 0 {
        let error = std::io::Error::last_os_error();
        return match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_INSUFFICIENT_BUFFER) => Err(error),
            // ERROR_NONE_MAPPED and its relatives: no account of that name.
            _ => Ok(None),
        };
    }
    sid_text(sid.as_mut_ptr().cast()).map(Some)
}

/// The numbers of the accounts called `users`, for the daemon's list of
/// gated users, and the names that are no account here.
pub fn resolve(users: &[String]) -> (Vec<u32>, Vec<String>) {
    let mut numbers = Vec::new();
    let mut missing = Vec::new();
    for user in users {
        match sid_of_account(user) {
            Ok(Some(sid)) => {
                let number = number(&sid);
                if !numbers.contains(&number) {
                    numbers.push(number);
                }
            }
            _ => missing.push(user.clone()),
        }
    }
    (numbers, missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_keeps_its_number_and_never_gets_the_administrators() {
        let first = number("S-1-5-21-1-2-3-1001");
        let second = number("S-1-5-21-1-2-3-1002");
        assert_ne!(first, second);
        assert_ne!(first, ADMINISTRATOR);
        assert_ne!(second, ADMINISTRATOR);
        assert_eq!(number("S-1-5-21-1-2-3-1001"), first);
    }

    #[test]
    fn an_administrator_is_root_unless_they_are_the_one_at_the_desk() {
        let admin = Who {
            number: 1001,
            administrator: true,
        };
        let user = Who {
            number: 1002,
            administrator: false,
        };
        assert_eq!(admin.uid_with(None), ADMINISTRATOR);
        assert_eq!(admin.uid_with(Some(1002)), ADMINISTRATOR);
        // At the desk they are themselves, so their idle reports count.
        assert_eq!(admin.uid_with(Some(1001)), 1001);
        assert_eq!(user.uid_with(None), 1002);
        assert_eq!(user.uid_with(Some(1001)), 1002);
        assert_eq!(user.uid_with(Some(1002)), 1002);
    }

    #[test]
    fn this_process_is_someone() {
        // Elevated (as on a CI runner) it is the administrator; otherwise
        // it is an ordinary account. Either way the answer is stable.
        let own = own().unwrap();
        assert_eq!(super::own().unwrap(), own);
    }

    /// The two ways an account's SID is learnt agree: from a token (how a
    /// peer on the pipe is known) and from a name (how the desk's user is).
    #[test]
    fn a_token_and_a_name_give_the_same_sid_for_this_user() {
        let from_token = token_sid(&process_token().unwrap()).unwrap();
        assert!(from_token.starts_with("S-1-5-"), "{from_token}");
        let name = format!(
            "{}\\{}",
            std::env::var("USERDOMAIN").unwrap(),
            std::env::var("USERNAME").unwrap()
        );
        assert_eq!(sid_of_account(&name).unwrap(), Some(from_token));
    }

    #[test]
    fn the_system_account_resolves_and_a_made_up_one_does_not() {
        let system = sid_of_account("SYSTEM").unwrap();
        assert_eq!(system.as_deref(), Some("S-1-5-18"));
        assert_eq!(
            sid_of_account("desk-gate-no-such-account-4c1d").unwrap(),
            None
        );
        let (numbers, missing) = resolve(&[
            "SYSTEM".to_string(),
            "desk-gate-no-such-account-4c1d".to_string(),
            "SYSTEM".to_string(),
        ]);
        assert_eq!(numbers.len(), 1);
        assert_eq!(missing, ["desk-gate-no-such-account-4c1d"]);
    }
}
