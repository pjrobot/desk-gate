//! The [`SessionProbe`] for Windows: the sessions Remote Desktop Services
//! lists, which on a desktop are the console and anyone who switched user or
//! connected over Remote Desktop.
//!
//! The desk is the session someone is in front of: the one that is active,
//! on the console if there are two, and failing that one whose user is
//! logged in but away (switched from, or disconnected), which then reads as
//! switched away. A session over Remote Desktop counts: whoever is in it is
//! using the machine.

use windows_sys::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_SESSION_INFOW, WTS_SESSIONSTATE_LOCK, WTSActive,
    WTSEnumerateSessionsW, WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSINFOEXW,
    WTSQuerySessionInformationW, WTSSessionInfoEx,
};

use super::identity;
use crate::platform::{BackendError, Result, SessionProbe};
use crate::session::DeskSession;

/// A session as Windows describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WtsSession {
    pub id: u32,
    /// `DOMAIN\user`, or `None` when nobody is logged in to it (the services'
    /// session, a logon screen).
    pub user: Option<String>,
    /// Connected and taking input, as opposed to disconnected or switched
    /// away from.
    pub active: bool,
    /// It is the one on the machine's own screen and keyboard.
    pub console: bool,
    /// Locked, as far as Windows says. Not knowing reads as unlocked, which
    /// is the answer that keeps the clients out.
    pub locked: bool,
}

/// The session the decision is about: an active one before an inactive one,
/// the console before another, then the lowest id. Sessions nobody is logged
/// in to are not candidates.
pub fn pick(sessions: &[WtsSession]) -> Option<&WtsSession> {
    sessions
        .iter()
        .filter(|session| session.user.is_some())
        .min_by_key(|session| (!session.active, !session.console, session.id))
}

/// UTF-16 up to the first NUL, as the fixed-size name fields hold it.
fn text(field: &[u16]) -> String {
    let end = field
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(field.len());
    String::from_utf16_lossy(&field[..end])
}

/// The ids of every session on this machine.
#[allow(unsafe_code)]
fn session_ids() -> std::io::Result<Vec<u32>> {
    let mut list: *mut WTS_SESSION_INFOW = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: on success `list` points at `count` entries allocated by the
    // function. They are read within that count and freed with
    // WTSFreeMemory, as its documentation says to.
    unsafe {
        if WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut list, &mut count) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let ids = std::slice::from_raw_parts(list, count as usize)
            .iter()
            .map(|entry| entry.SessionId)
            .collect();
        WTSFreeMemory(list.cast());
        Ok(ids)
    }
}

/// What Windows says about session `id`. A session that can't be read is an
/// error, not an absence: leaving it out could make an occupied desk look
/// empty. One that ended since it was listed is an error too, for one tick.
#[allow(unsafe_code)]
fn describe(id: u32, console: u32) -> std::io::Result<WtsSession> {
    let mut buffer: *mut u16 = std::ptr::null_mut();
    let mut bytes = 0;
    // SAFETY: on success `buffer` points at `bytes` bytes allocated by the
    // function, holding a WTSINFOEXW when that many bytes came back. It is
    // copied out without assuming alignment, then freed with WTSFreeMemory.
    let info = unsafe {
        if WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            id,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let info = (bytes as usize >= std::mem::size_of::<WTSINFOEXW>())
            .then(|| std::ptr::read_unaligned(buffer.cast::<WTSINFOEXW>()));
        WTSFreeMemory(buffer.cast());
        info
    };
    let Some(info) = info.filter(|info| info.Level == 1) else {
        return Err(std::io::Error::other("an answer of an unknown shape"));
    };
    // SAFETY: level 1 is the union's one member, and the level was checked.
    let level1 = unsafe { info.Data.WTSInfoExLevel1 };
    let name = text(&level1.UserName);
    let domain = text(&level1.DomainName);
    let user = match (domain.is_empty(), name.is_empty()) {
        (_, true) => None,
        (true, false) => Some(name),
        (false, false) => Some(format!("{domain}\\{name}")),
    };
    Ok(WtsSession {
        id,
        user,
        active: level1.SessionState == WTSActive,
        console: id == console,
        locked: level1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK,
    })
}

/// Every session on this machine, for `desk-gate probe` and the probe below.
#[allow(unsafe_code)]
pub fn sessions() -> Result<Vec<WtsSession>> {
    // SAFETY: the function takes nothing and returns a number.
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    let ids = session_ids()
        .map_err(|e| BackendError::new(format!("can't list the login sessions: {e}")))?;
    ids.into_iter()
        .map(|id| {
            describe(id, console)
                .map_err(|e| BackendError::new(format!("can't read login session {id}: {e}")))
        })
        .collect()
}

/// The desk session, from Remote Desktop Services.
pub struct WtsSessions;

impl SessionProbe for WtsSessions {
    fn desk(&mut self) -> Result<Option<DeskSession>> {
        let sessions = sessions()?;
        let Some(desk) = pick(&sessions) else {
            return Ok(None);
        };
        let user = desk.user.as_deref().unwrap_or_default();
        // Not knowing whose session it is must not read as "nobody's": the
        // error blocks.
        let sid = identity::sid_of_account(user)
            .map_err(|e| BackendError::new(format!("can't look up the desk's user: {e}")))?
            .ok_or_else(|| {
                BackendError::new(format!("session {}'s user is not an account here", desk.id))
            })?;
        Ok(Some(DeskSession {
            id: desk.id.to_string(),
            uid: identity::number(&sid),
            locked: desk.locked,
            foreground: desk.active,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: u32, user: Option<&str>, active: bool, console: bool) -> WtsSession {
        WtsSession {
            id,
            user: user.map(str::to_string),
            active,
            console,
            locked: false,
        }
    }

    #[test]
    fn sessions_with_nobody_logged_in_are_not_the_desk() {
        // The services' session, and a console showing the logon screen.
        let sessions = [session(0, None, false, false), session(1, None, true, true)];
        assert_eq!(pick(&sessions), None);
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn the_active_session_is_the_desk_and_the_console_wins_a_tie() {
        let sessions = [
            session(0, None, false, false),
            session(1, Some("PC\\away"), false, false),
            session(2, Some("PC\\remote"), true, false),
            session(3, Some("PC\\here"), true, true),
        ];
        assert_eq!(pick(&sessions).map(|s| s.id), Some(3));
        // Without the console's, the one over Remote Desktop is the desk.
        assert_eq!(pick(&sessions[..3]).map(|s| s.id), Some(2));
    }

    #[test]
    fn a_user_who_switched_away_is_still_the_desk_but_not_active() {
        // The console shows the logon screen; the user's session is parked.
        let sessions = [
            session(1, Some("PC\\away"), false, false),
            session(2, None, true, true),
        ];
        let desk = pick(&sessions).unwrap();
        assert_eq!(desk.id, 1);
        assert!(!desk.active);
    }

    #[test]
    fn names_stop_at_the_nul() {
        assert_eq!(text(&[0x61, 0x62, 0, 0x63]), "ab");
        assert_eq!(text(&[0; 4]), "");
        assert_eq!(text(&[0x61]), "a");
    }

    #[test]
    fn the_sessions_of_this_machine_can_be_read() {
        // A CI runner has at least the services' session; a desktop has the
        // console's too. Which one is the desk depends on the machine.
        let sessions = sessions().unwrap();
        assert!(!sessions.is_empty());
        eprintln!("NOTE sessions here: {sessions:?}");
        eprintln!("NOTE desk here: {:?}", WtsSessions.desk());
    }
}
