//! Which login session is "the desk".
//!
//! The bash version watched one named user's graphical session. The daemon
//! is not that user any more, so it looks at every local graphical session
//! and picks the one a person could be sitting at: the one in the
//! foreground, or failing that any other, which then reads as switched away
//! from.

/// A login session as the session manager describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginSession {
    pub id: String,
    pub uid: u32,
    /// logind's `Class`: `user`, `greeter`, `lock-screen`, `manager`, ...
    pub class: String,
    /// logind's `Type`: `wayland`, `x11`, `mir`, `tty`, `unspecified`, ...
    pub kind: String,
    pub remote: bool,
    /// logind's `State`: `online`, `active` or `closing`.
    pub state: String,
    pub active: bool,
    pub locked: bool,
}

impl LoginSession {
    /// A person's own graphical session on this machine's screen. A greeter,
    /// a remote desktop session and one that is shutting down are not.
    fn at_the_desk(&self) -> bool {
        self.class == "user"
            && matches!(self.kind.as_str(), "wayland" | "x11" | "mir")
            && !self.remote
            && self.state != "closing"
    }
}

/// The session the decision is about, and whose user may steer the gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeskSession {
    pub id: String,
    pub uid: u32,
    pub locked: bool,
    pub foreground: bool,
}

/// The foreground graphical session if there is one, else the first of the
/// others (lowest id), else none.
pub fn pick(sessions: &[LoginSession]) -> Option<DeskSession> {
    let mut graphical: Vec<&LoginSession> = sessions.iter().filter(|s| s.at_the_desk()).collect();
    // Active first; among equals, numeric ids ascending.
    graphical.sort_by_key(|s| {
        (
            !s.active,
            s.id.parse::<u64>().unwrap_or(u64::MAX),
            s.id.clone(),
        )
    });
    graphical.first().map(|s| DeskSession {
        id: s.id.clone(),
        uid: s.uid,
        locked: s.locked,
        foreground: s.active,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wayland(id: &str, uid: u32) -> LoginSession {
        LoginSession {
            id: id.to_string(),
            uid,
            class: "user".to_string(),
            kind: "wayland".to_string(),
            remote: false,
            state: "active".to_string(),
            active: true,
            locked: false,
        }
    }

    #[test]
    fn nobody_logged_in_is_no_session() {
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn a_greeter_an_ssh_login_and_a_user_manager_are_not_the_desk() {
        let greeter = LoginSession {
            class: "greeter".to_string(),
            ..wayland("c1", 120)
        };
        let ssh = LoginSession {
            kind: "tty".to_string(),
            remote: true,
            ..wayland("5", 1000)
        };
        let manager = LoginSession {
            class: "manager".to_string(),
            kind: "unspecified".to_string(),
            ..wayland("6", 1000)
        };
        assert_eq!(pick(&[greeter, ssh, manager]), None);
    }

    #[test]
    fn a_remote_desktop_session_is_not_the_desk() {
        let remote = LoginSession {
            remote: true,
            ..wayland("7", 1000)
        };
        assert_eq!(pick(&[remote]), None);
    }

    #[test]
    fn a_session_that_is_closing_is_not_the_desk() {
        let closing = LoginSession {
            state: "closing".to_string(),
            active: false,
            ..wayland("2", 1000)
        };
        assert_eq!(pick(&[closing]), None);
    }

    #[test]
    fn the_foreground_session_is_picked_over_one_switched_away_from() {
        let away = LoginSession {
            active: false,
            state: "online".to_string(),
            locked: true,
            ..wayland("2", 1000)
        };
        let here = LoginSession {
            kind: "x11".to_string(),
            ..wayland("9", 1001)
        };
        let picked = pick(&[away, here]).unwrap();
        assert_eq!((picked.id.as_str(), picked.uid), ("9", 1001));
        assert!(picked.foreground && !picked.locked);
    }

    #[test]
    fn with_none_in_the_foreground_the_lowest_id_is_picked_as_switched_away() {
        let mut a = wayland("12", 1001);
        let mut b = wayland("3", 1000);
        a.active = false;
        b.active = false;
        let picked = pick(&[a, b]).unwrap();
        assert_eq!(picked.id, "3");
        assert!(!picked.foreground);
    }

    #[test]
    fn the_lock_state_is_carried() {
        let locked = LoginSession {
            locked: true,
            ..wayland("2", 1000)
        };
        assert!(pick(&[locked]).unwrap().locked);
    }
}
