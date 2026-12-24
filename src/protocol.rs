//! What the CLI and the agent say to the daemon, and what it answers.
//!
//! One Unix socket, one JSON object per line each way. The daemon identifies
//! the peer itself (`SO_PEERCRED`); nothing in a request says who is asking.

use serde::{Deserialize, Serialize};

use crate::decide::Mode;

/// A request line is at most this long. Longer ones are refused unread.
pub const MAX_LINE: u64 = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// The current verdict.
    Status,
    /// `desk-gate allow|block [DURATION]`. Without `seconds` it lasts until
    /// `auto` or a reboot.
    Override {
        mode: Mode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u64>,
    },
    /// `desk-gate auto`: drop the override.
    Auto,
    /// An agent introducing itself; the answer carries the idle threshold.
    Hello,
    /// An agent's report. It is repeated while it holds: a report the daemon
    /// has not heard again for a while stops counting.
    Idle { idle: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    /// Answer to `hello`: how long without input counts as idle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_seconds: Option<u64>,
}

impl Response {
    pub fn ok() -> Self {
        Self {
            ok: true,
            ..Self::default()
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(message.into()),
            ..Self::default()
        }
    }

    pub fn status(status: Status) -> Self {
        Self {
            ok: true,
            status: Some(status),
            ..Self::default()
        }
    }
}

/// The daemon's verdict, as `status` shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// `allowed` or `blocked`.
    pub verdict: String,
    pub since: u64,
    pub reason: String,
    /// The gated addresses and users, as configured, space-separated.
    pub clients: String,
    /// Set while a GPU-fault cooldown is the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_fault: Option<GpuFault>,
    /// What the desk says by itself, whatever the verdict is: under an
    /// override or a safety block the reason above does not say whether
    /// anyone is there. Absent when the daemon has stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desk: Option<DeskStatus>,
}

/// The desk without overrides, the memory floor or the GPU cooldown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeskStatus {
    /// Whether the desk alone would let the clients in.
    pub free: bool,
    /// The reason it would give, in the state file's words: `session locked`,
    /// `idle for 10+ min`, `session 2 in use` and the rest.
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GpuFault {
    pub at: f64,
    pub cooldown_seconds: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_one_tagged_object() {
        let line = serde_json::to_string(&Request::Override {
            mode: Mode::Allow,
            seconds: Some(7200),
        })
        .unwrap();
        assert_eq!(line, r#"{"cmd":"override","mode":"allow","seconds":7200}"#);
        assert_eq!(
            serde_json::from_str::<Request>(r#"{"cmd":"status"}"#).unwrap(),
            Request::Status
        );
        assert_eq!(
            serde_json::from_str::<Request>(r#"{"cmd":"idle","idle":true}"#).unwrap(),
            Request::Idle { idle: true }
        );
        assert_eq!(
            serde_json::from_str::<Request>(r#"{"cmd":"override","mode":"block"}"#).unwrap(),
            Request::Override {
                mode: Mode::Block,
                seconds: None
            }
        );
    }

    #[test]
    fn what_is_not_a_request_is_refused() {
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"frobnicate"}"#).is_err());
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"override","mode":"open"}"#).is_err());
    }

    #[test]
    fn responses_leave_out_what_they_do_not_carry() {
        assert_eq!(
            serde_json::to_string(&Response::ok()).unwrap(),
            r#"{"ok":true}"#
        );
        assert_eq!(
            serde_json::to_string(&Response::error("no")).unwrap(),
            r#"{"ok":false,"error":"no"}"#
        );
    }
}
