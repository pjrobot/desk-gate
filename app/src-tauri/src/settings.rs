//! The daemon's settings, as the window shows and changes them.
//!
//! Adding a client or a port only tightens the gate, so the daemon takes it
//! from the person at the desk, and it goes over the socket like an override.
//! Everything else needs an administrator. The app has no such rights and
//! never gets them: it has the system ask for a password and run
//! `desk-gate config` with them ([`crate::elevate`]), and the daemon decides
//! as it would for anyone who typed that.

use desk_gate::clock::SystemZone;
use desk_gate::protocol::{List, Number, Request, Response, Settings};
use desk_gate::settings::in_range;
use serde::{Deserialize, Serialize};

use crate::elevate::{self, NotRun};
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
    /// Without a value, back to the default.
    Set {
        setting: Number,
        value: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Answer {
    /// Why it was not done. Closing the password prompt is not an error.
    pub error: Option<String>,
    /// The settings now; absent when the daemon would not say.
    pub settings: Option<Settings>,
}

/// The settings in force.
pub fn read() -> Answer {
    ask(&Request::Settings)
}

/// Makes `change`. This may wait for as long as a password prompt is open.
pub fn change(change: Change) -> Answer {
    let args = match change {
        Change::Add { list, value } => return ask(&Request::Add { list, value }),
        Change::Remove { list, value } => ["remove".to_string(), list.name().to_string(), value],
        Change::Set { setting, value } => {
            // Before a password is asked for, not after.
            if let Some(Err(error)) = value.map(|value| in_range(setting, value)) {
                return Answer {
                    error: Some(error),
                    ..read()
                };
            }
            let value = value.map_or_else(|| "default".to_string(), |value| value.to_string());
            ["set".to_string(), setting.name().to_string(), value]
        }
    };
    let error = match elevate::config(&args) {
        Ok(()) | Err(NotRun::Dismissed) => None,
        Err(NotRun::Failed(why)) => Some(why),
    };
    let now = read();
    Answer {
        error: error.or(now.error),
        settings: now.settings,
    }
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
    use desk_gate::protocol::{Entry, Origin, Value};

    use super::*;

    fn settings() -> Settings {
        let entry = |value: &str, managed| Entry {
            value: value.to_string(),
            managed,
        };
        let value = |value, from| Value { value, from };
        Settings {
            file: "/etc/desk-gate/desk-gate.toml".to_string(),
            sources: vec![entry("192.0.2.10", true), entry("2001:db8::10", false)],
            users: vec![entry("ci-runner", false)],
            ports: vec![entry("11434", false)],
            idle_minutes: value(10, Origin::Default),
            drain_seconds: value(60, Origin::Daemon),
            min_mem_available_mib: value(8192, Origin::File),
            gpu_reset_cooldown_minutes: value(30, Origin::Default),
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
        assert_eq!(std::fs::read_to_string(path).unwrap(), text);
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

    #[test]
    fn a_number_out_of_range_is_refused_before_any_password() {
        let answer = change(Change::Set {
            setting: Number::IdleMinutes,
            value: Some(0),
        });
        assert_eq!(
            answer.error.as_deref(),
            Some("idle_minutes must be from 1 to 1440")
        );
    }
}
