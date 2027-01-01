//! What the CLI and the agent say to the daemon, and what it answers.
//!
//! One Unix socket, one JSON object per line each way. The daemon identifies
//! the peer itself (`SO_PEERCRED`); nothing in a request says who is asking.

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::decide::{Mode, Override};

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
    /// An agent introducing itself; the answer carries the idle threshold
    /// and the daemon's version.
    Hello,
    /// An agent's report. It is repeated while it holds: a report the daemon
    /// has not heard again for a while stops counting.
    Idle { idle: bool },
    /// The settings a person can change.
    Settings,
    /// Whom the gate has refused lately.
    Refusals,
    /// Gate one more client, or one more port. This and the two below are for
    /// whoever may override: the user at the desk, or root.
    Add { list: List, value: String },
    /// Take one out again.
    Remove { list: List, value: String },
    /// Call a gated client something; without `label`, only by its address or
    /// name again.
    Label {
        list: List,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Change a number; without `value`, back to the default.
    Set {
        setting: Number,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<u64>,
    },
}

/// The settings that are lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum List {
    Sources,
    Users,
    Ports,
}

impl List {
    pub const ALL: [Self; 3] = [Self::Sources, Self::Users, Self::Ports];

    /// Its name in `desk-gate.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sources => "sources",
            Self::Users => "users",
            Self::Ports => "ports",
        }
    }
}

/// The settings that are one number and can be changed while the daemon
/// runs. The others are tuning, and only `desk-gate.toml` has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Number {
    IdleMinutes,
    DrainSeconds,
    MinMemAvailableMib,
    GpuResetCooldownMinutes,
}

impl Number {
    pub const ALL: [Self; 4] = [
        Self::IdleMinutes,
        Self::DrainSeconds,
        Self::MinMemAvailableMib,
        Self::GpuResetCooldownMinutes,
    ];

    /// Its name in `desk-gate.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Self::IdleMinutes => "idle_minutes",
            Self::DrainSeconds => "drain_seconds",
            Self::MinMemAvailableMib => "min_mem_available_mib",
            Self::GpuResetCooldownMinutes => "gpu_reset_cooldown_minutes",
        }
    }
}

/// The settings in force, as `settings` and every change answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The file they are in: `desk-gate.toml`, by its full path.
    pub file: String,
    pub sources: Vec<String>,
    pub users: Vec<String>,
    /// Whether `users` are gated here, or only kept from overriding the gate.
    pub gates_users: bool,
    pub ports: Vec<String>,
    /// What the gated clients are called, by their entry in `sources` or
    /// `users`. A daemon without labels (0.2.3 and before) leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<BTreeMap<String, String>>,
    pub idle_minutes: Value,
    pub drain_seconds: Value,
    pub min_mem_available_mib: Value,
    pub gpu_reset_cooldown_minutes: Value,
}

impl Settings {
    pub fn list(&self, list: List) -> &[String] {
        match list {
            List::Sources => &self.sources,
            List::Users => &self.users,
            List::Ports => &self.ports,
        }
    }

    /// `client` with its label, if it has one: `Kitchen laptop (192.0.2.10)`.
    pub fn called(&self, client: &str) -> String {
        match self.labels.as_ref().and_then(|labels| labels.get(client)) {
            Some(label) => format!("{label} ({client})"),
            None => client.to_string(),
        }
    }

    pub fn number(&self, number: Number) -> Value {
        match number {
            Number::IdleMinutes => self.idle_minutes,
            Number::DrainSeconds => self.drain_seconds,
            Number::MinMemAvailableMib => self.min_mem_available_mib,
            Number::GpuResetCooldownMinutes => self.gpu_reset_cooldown_minutes,
        }
    }
}

/// One number, and what it is when the file says nothing of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Value {
    pub value: u64,
    pub default: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    /// Answer to `settings`, and to each change that was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
    /// Answer to `refusals`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusals: Option<Refusals>,
    /// Answer to `hello` and to `idle`: how long without input counts as
    /// idle. An agent that watches for another length should start over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_seconds: Option<u64>,
    /// Answer to `hello`: the daemon's version, so that an agent left running
    /// across an upgrade can tell. A daemon before 0.2.0 final leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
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

/// Whom the gate has refused, as far back as it counts: a day at most, and
/// not past the last time the firewall table was loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusals {
    /// Epoch seconds from which every refusal is in here.
    pub since: u64,
    pub refused: Vec<Refused>,
}

/// One client at one port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    #[serde(flatten)]
    pub client: Client,
    pub port: u16,
    /// How many connections. One request can be several: many programs try
    /// again by themselves.
    pub times: u64,
    /// Epoch seconds of the last one.
    pub last: u64,
}

/// `"address": "192.0.2.10"` or `"uid": 947`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Client {
    Address(IpAddr),
    Uid(u32),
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
    /// The override in force, if any. It is reported even while a safety
    /// rule comes before it, when `reason` does not mention it.
    #[serde(default, rename = "override", skip_serializing_if = "Option::is_none")]
    pub override_: Option<OverrideStatus>,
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

/// An override as `status` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverrideStatus {
    pub mode: Mode,
    /// Epoch seconds; absent when it lasts until `auto` or a reboot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
}

impl From<Override> for OverrideStatus {
    fn from(over: Override) -> Self {
        Self {
            mode: over.mode,
            until: (over.expiry != 0).then_some(over.expiry),
        }
    }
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
    fn a_refused_client_is_an_address_or_a_uid() {
        let refused = |client| Refused {
            client,
            port: 11434,
            times: 3,
            last: 7,
        };
        for (client, text) in [
            (
                Client::Address("192.0.2.10".parse().unwrap()),
                r#"{"address":"192.0.2.10","port":11434,"times":3,"last":7}"#,
            ),
            (
                Client::Uid(947),
                r#"{"uid":947,"port":11434,"times":3,"last":7}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&refused(client)).unwrap(), text);
            assert_eq!(
                serde_json::from_str::<Refused>(text).unwrap(),
                refused(client)
            );
        }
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

    #[test]
    fn a_status_names_the_override_only_when_there_is_one() {
        let mut status = Status {
            verdict: "blocked".to_string(),
            since: 7,
            reason: "GPU reset cooldown".to_string(),
            clients: "192.0.2.10".to_string(),
            gpu_fault: None,
            desk: None,
            override_: None,
        };
        let plain = serde_json::to_string(&status).unwrap();
        assert!(!plain.contains("override"));
        // A status from a daemon that predates the field still reads.
        assert_eq!(serde_json::from_str::<Status>(&plain).unwrap(), status);

        status.override_ = Some(
            Override {
                mode: Mode::Allow,
                expiry: 1_797_851_520,
            }
            .into(),
        );
        let line = serde_json::to_string(&status).unwrap();
        assert!(line.ends_with(r#""override":{"mode":"allow","until":1797851520}}"#));
        assert_eq!(serde_json::from_str::<Status>(&line).unwrap(), status);

        let forever = OverrideStatus::from(Override {
            mode: Mode::Block,
            expiry: 0,
        });
        assert_eq!(
            serde_json::to_string(&forever).unwrap(),
            r#"{"mode":"block"}"#
        );
    }
}
