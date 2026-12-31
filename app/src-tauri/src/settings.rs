//! The daemon's settings, as the window shows and changes them.
//!
//! Both go over the socket like an override, and the daemon takes a change
//! from whoever it would take an override from.

use desk_gate::clock::SystemZone;
use desk_gate::protocol::{List, Number, Request, Response, Settings};
use serde::{Deserialize, Serialize};

use crate::gate::Gate;
use crate::transport::{self, TransportError};

/// A change the window may ask for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Change {
    Add {
        list: List,
        value: String,
    },
    Remove {
        list: List,
        value: String,
    },
    /// Without a label, only the address or name again.
    Label {
        list: List,
        value: String,
        label: Option<String>,
    },
    /// Without a value, back to the default.
    Set {
        setting: Number,
        value: Option<u64>,
    },
}

impl From<Change> for Request {
    fn from(change: Change) -> Self {
        match change {
            Change::Add { list, value } => Request::Add { list, value },
            Change::Remove { list, value } => Request::Remove { list, value },
            Change::Label { list, value, label } => Request::Label { list, value, label },
            Change::Set { setting, value } => Request::Set { setting, value },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Answer {
    /// Why it was not done, in the daemon's words where it answered.
    pub error: Option<String>,
    /// The settings now; absent when the daemon would not say.
    pub settings: Option<Settings>,
}

/// The settings in force.
pub fn read() -> Answer {
    ask(&Request::Settings)
}

/// Makes `change`.
pub fn change(change: Change) -> Answer {
    ask(&change.into())
}

fn ask(request: &Request) -> Answer {
    let endpoint = transport::endpoint();
    match transport::ask(&endpoint, request) {
        Ok(response) => answered(response),
        Err(error) => unanswered(error, &endpoint),
    }
}

fn answered(response: Response) -> Answer {
    let error = (!response.ok || response.settings.is_none()).then(|| {
        response
            .error
            .unwrap_or_else(|| "the daemon gave no answer".to_string())
    });
    Answer {
        error,
        settings: response.settings,
    }
}

fn unanswered(error: TransportError, endpoint: &std::path::Path) -> Answer {
    let gate = Gate::from_answer(Err(error), endpoint, &SystemZone::new());
    Answer {
        error: Some(gate.status_line().to_string()),
        settings: None,
    }
}

#[cfg(test)]
mod tests {
    use desk_gate::protocol::Value;

    use super::*;

    fn settings() -> Settings {
        let value = |value, default| Value { value, default };
        Settings {
            file: "/etc/desk-gate/desk-gate.toml".to_string(),
            sources: vec!["192.0.2.10".to_string(), "2001:db8::10".to_string()],
            users: vec!["ci-runner".to_string()],
            gates_users: true,
            ports: vec!["11434".to_string()],
            labels: Some([("192.0.2.10".to_string(), "Build box".to_string())].into()),
            idle_minutes: value(10, 10),
            drain_seconds: value(60, 120),
            min_mem_available_mib: value(8192, 8192),
            gpu_reset_cooldown_minutes: value(0, 0),
        }
    }

    /// The window's tests read this file, so a field renamed here fails there.
    #[test]
    fn the_window_is_sent_what_the_fixture_says() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/settings.json");
        let answer = answered(Response {
            settings: Some(settings()),
            ..Response::ok()
        });
        let text = serde_json::to_string_pretty(&answer).unwrap() + "\n";
        if std::env::var_os("DESK_GATE_WRITE_FIXTURES").is_some() {
            std::fs::write(path, &text).unwrap();
        }
        // By what it says: the window's formatter lays the file out its own way.
        let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
        assert_eq!(read(&std::fs::read_to_string(path).unwrap()), read(&text));
    }

    #[test]
    fn the_window_asks_in_these_words() {
        let read = |text: &str| serde_json::from_str::<Change>(text).unwrap();
        assert_eq!(
            read(r#"{"change":"add","list":"sources","value":"192.0.2.20"}"#),
            Change::Add {
                list: List::Sources,
                value: "192.0.2.20".to_string()
            }
        );
        assert_eq!(
            read(r#"{"change":"label","list":"users","value":"ci-runner","label":null}"#),
            Change::Label {
                list: List::Users,
                value: "ci-runner".to_string(),
                label: None
            }
        );
        assert_eq!(
            read(r#"{"change":"set","setting":"idle_minutes","value":null}"#),
            Change::Set {
                setting: Number::IdleMinutes,
                value: None
            }
        );
    }

    #[test]
    fn a_refusal_is_given_in_the_daemons_words() {
        let answer = answered(Response::error("root can't be gated"));
        assert_eq!(answer.error.as_deref(), Some("root can't be gated"));
        assert_eq!(answer.settings, None);
    }
}
