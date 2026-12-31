//! The connection check, as the window shows it: what the daemon says of the
//! gate, then what this machine shows of the ports behind it.

use desk_gate::check::{self, Finding};
use desk_gate::clock::SystemZone;
use desk_gate::protocol::{Refusals, Request};
use serde::Serialize;

use crate::gate::Gate;
use crate::{settings, transport};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// Why there are no findings, in the daemon's words where it answered.
    pub error: Option<String>,
    pub findings: Vec<Finding>,
}

fn unable(error: String) -> Report {
    Report {
        error: Some(error),
        findings: Vec::new(),
    }
}

/// Whom the gate refused, if the daemon counts it.
fn refusals() -> Option<Refusals> {
    transport::ask(&transport::endpoint(), &Request::Refusals)
        .ok()?
        .refusals
}

/// Looks. It can take a few seconds, when a service doesn't answer.
pub fn run() -> Report {
    let endpoint = transport::endpoint();
    let answer = transport::ask(&endpoint, &Request::Status);
    let status = match &answer {
        Ok(response) if response.ok => response.status.clone(),
        _ => None,
    };
    let Some(status) = status else {
        let gate = Gate::from_answer(answer, &endpoint, &SystemZone::new());
        return unable(gate.status_line().to_string());
    };
    let answer = settings::read();
    match (answer.settings, answer.error) {
        (Some(settings), None) => Report {
            error: None,
            findings: check::run(&status, &settings, refusals().as_ref(), &SystemZone::new()),
        },
        (_, error) => unable(error.unwrap_or_else(|| "the daemon gave no answer".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use desk_gate::check::Outcome;

    use super::*;

    /// The window's tests read this file, so a field renamed here fails there.
    #[test]
    fn the_window_is_sent_the_report_the_fixture_says() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/check.json");
        let finding = |port, outcome, says: &str, advice: Option<&str>| Finding {
            port,
            outcome,
            says: says.to_string(),
            advice: advice.map(str::to_string),
        };
        let report = Report {
            error: None,
            findings: vec![
                finding(
                    None,
                    Outcome::Note,
                    "The gate is shut: session 3 in use. Gated clients are refused until it opens.",
                    None,
                ),
                finding(
                    Some(8188),
                    Outcome::Problem,
                    "It listens for programs on this machine only, so no other machine can reach it.",
                    Some(
                        "If it is ComfyUI: start it with --listen 0.0.0.0. Everyone on your network can use it then: desk-gate stops only the clients you list.",
                    ),
                ),
                finding(
                    Some(11434),
                    Outcome::Note,
                    "192.0.2.10 was refused 3 times, last at 18:08.",
                    None,
                ),
                finding(
                    Some(11434),
                    Outcome::Fine,
                    "Something is listening, and open to other machines.",
                    None,
                ),
                finding(
                    Some(11434),
                    Outcome::Note,
                    "No gated client is connected to it now.",
                    None,
                ),
                finding(Some(11434), Outcome::Fine, "It answers requests.", None),
            ],
        };
        let sent = serde_json::to_value(&report).unwrap();
        if std::env::var_os("DESK_GATE_WRITE_FIXTURES").is_some() {
            let text = serde_json::to_string_pretty(&sent).unwrap() + "\n";
            std::fs::write(path, text).unwrap();
        }
        let held = std::fs::read_to_string(path).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&held).unwrap(),
            sent
        );
    }
}
