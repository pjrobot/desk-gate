//! What the app knows about the gate: the daemon's last answer, or why there
//! was none, and the changes seen since the app started.
//!
//! Everything here is plain values. Asking the daemon is `transport`, and
//! showing the result is `tray` and the window.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;

use desk_gate::clock::LocalTime;
use desk_gate::decide::{Mode, Reason, Verdict};
use desk_gate::gpu;
use desk_gate::protocol::{OverrideStatus, Response, Status};
use desk_gate::state::{NOT_RUNNING, State};
use serde::Serialize;

use crate::transport::TransportError;

/// How many changes the app remembers.
const HISTORY: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    NotRunning,
    NotPermitted,
    Failed,
}

/// One look at the gate.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Gate {
    /// The daemon's verdict.
    Status {
        status: Status,
        /// The sentence `desk-gate status` prints for it.
        status_line: String,
        /// `GPU reset at 14:02, cooling down until 14:32`, while that holds.
        gpu_detail: Option<String>,
    },
    /// The daemon answered, but not with a verdict (`no state yet`).
    Refused {
        message: String,
        status_line: String,
    },
    /// The daemon could not be asked.
    Unreachable {
        cause: Cause,
        /// The system's words, when the cause is `failed`.
        message: String,
        status_line: String,
        socket: String,
    },
}

/// Which picture the tray shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayState {
    Allowed,
    Blocked,
    /// Blocked by the memory floor or the GPU cooldown, which come before
    /// any override.
    Safety,
    OverrideAllow,
    OverrideBlock,
    Unreachable,
}

impl Gate {
    /// What an attempt to ask the daemon for its status came to.
    pub fn from_answer(
        answer: Result<Response, TransportError>,
        endpoint: &Path,
        time: &dyn LocalTime,
    ) -> Self {
        match answer {
            Ok(Response {
                ok: true,
                status: Some(status),
                ..
            }) => Self::from_status(status, time),
            Ok(response) => {
                let message = response
                    .error
                    .unwrap_or_else(|| "the daemon gave no answer".to_string());
                Gate::Refused {
                    status_line: format!("desk-gate: {message}"),
                    message,
                }
            }
            Err(error) => {
                let (cause, message, status_line) = match error {
                    TransportError::NotRunning => {
                        (Cause::NotRunning, String::new(), NOT_RUNNING.to_string())
                    }
                    TransportError::NotPermitted => {
                        (Cause::NotPermitted, String::new(), NOT_RUNNING.to_string())
                    }
                    TransportError::Failed(message) => {
                        let line = format!("desk-gate: {message}");
                        (Cause::Failed, message, line)
                    }
                };
                Gate::Unreachable {
                    cause,
                    message,
                    status_line,
                    socket: endpoint.display().to_string(),
                }
            }
        }
    }

    pub fn from_status(status: Status, time: &dyn LocalTime) -> Self {
        // The same reading of the verdict as the CLI's.
        let state = State {
            verdict: if status.verdict == "allowed" {
                Verdict::Allow
            } else {
                Verdict::Block
            },
            since: status.since,
            reason: status.reason.clone(),
        };
        Gate::Status {
            status_line: state.status_line(&status.clients, time),
            gpu_detail: status
                .gpu_fault
                .map(|fault| gpu::detail(fault.at, fault.cooldown_seconds, time)),
            status,
        }
    }

    /// The sentence `desk-gate status` would print now: the tray's tooltip.
    pub fn status_line(&self) -> &str {
        match self {
            Gate::Status { status_line, .. }
            | Gate::Refused { status_line, .. }
            | Gate::Unreachable { status_line, .. } => status_line,
        }
    }

    pub fn tray_state(&self) -> TrayState {
        let Gate::Status { status, .. } = self else {
            return TrayState::Unreachable;
        };
        tray_state_of(&status.verdict, &status.reason)
    }

    /// The override in force, as far as the daemon says. A daemon that does
    /// not report it still shows it in the reason, unless a safety rule is
    /// the reason.
    pub fn override_(&self) -> Option<OverrideStatus> {
        let Gate::Status { status, .. } = self else {
            return None;
        };
        status.override_.or_else(|| {
            is_override(&status.reason).then(|| OverrideStatus {
                mode: if status.verdict == "allowed" {
                    Mode::Allow
                } else {
                    Mode::Block
                },
                until: None,
            })
        })
    }

    /// What makes two looks the same for the history: the verdict and why,
    /// not how the times in it are worded.
    fn same_state(&self, other: &Gate) -> bool {
        match (self, other) {
            (Gate::Status { status: a, .. }, Gate::Status { status: b, .. }) => {
                a.verdict == b.verdict && a.reason == b.reason
            }
            (Gate::Refused { message: a, .. }, Gate::Refused { message: b, .. }) => a == b,
            (Gate::Unreachable { cause: a, .. }, Gate::Unreachable { cause: b, .. }) => a == b,
            _ => false,
        }
    }
}

/// The daemon's reasons are text. They are recognised here by writing each
/// one the way the daemon does and comparing, so the wording lives in one
/// place: `desk_gate::decide::Reason`.
pub fn is_safety(reason: &str) -> bool {
    if reason == Reason::MemoryUnreadable.to_string() || reason == Reason::GpuCooldown.to_string() {
        return true;
    }
    let digits: String = reason.chars().filter(char::is_ascii_digit).collect();
    digits
        .parse()
        .is_ok_and(|floor_mib| reason == Reason::MemoryLow { floor_mib }.to_string())
}

pub fn is_override(reason: &str) -> bool {
    if reason == (Reason::Override { until: None }).to_string() {
        return true;
    }
    reason.rsplit(' ').next().is_some_and(|until| {
        let until = Some(until.to_string());
        reason == Reason::Override { until }.to_string()
    })
}

pub fn tray_state_of(verdict: &str, reason: &str) -> TrayState {
    let allowed = verdict == "allowed";
    if is_safety(reason) {
        TrayState::Safety
    } else if is_override(reason) && allowed {
        TrayState::OverrideAllow
    } else if is_override(reason) {
        TrayState::OverrideBlock
    } else if allowed {
        TrayState::Allowed
    } else {
        TrayState::Blocked
    }
}

/// A change the app saw, and when.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    /// Epoch seconds at which the app noticed, which is later than it happened.
    pub at: u64,
    pub gate: Gate,
}

/// What the window is given.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    /// Absent until the daemon has been asked once.
    pub gate: Option<Gate>,
    /// Newest first.
    pub history: VecDeque<Change>,
    /// Epoch seconds of the last look.
    pub checked_at: u64,
}

/// The state the poller, the tray and the window's commands share.
#[derive(Default)]
pub struct Shared(Mutex<AppState>);

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, AppState> {
        // A panic while holding the lock leaves at worst a stale look, which
        // the next poll replaces.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Records a look at the gate. Returns whether anything the window or
    /// the tray shows has changed.
    pub fn observe(&self, gate: Gate, now: u64) -> bool {
        let mut state = self.lock();
        state.checked_at = now;
        if state.gate.as_ref() == Some(&gate) {
            return false;
        }
        if !state
            .gate
            .as_ref()
            .is_some_and(|before| before.same_state(&gate))
        {
            state.history.push_front(Change {
                at: now,
                gate: gate.clone(),
            });
            state.history.truncate(HISTORY);
        }
        state.gate = Some(gate);
        true
    }

    pub fn snapshot(&self) -> AppState {
        self.lock().clone()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use desk_gate::clock::Utc;
    use desk_gate::protocol::GpuFault;

    use super::*;

    pub(crate) const NOW: u64 = 1_797_844_320; // Mon 09:12 UTC

    pub(crate) fn status(verdict: &str, reason: &str) -> Status {
        Status {
            verdict: verdict.to_string(),
            since: NOW,
            reason: reason.to_string(),
            clients: "192.0.2.10 ci-runner".to_string(),
            gpu_fault: None,
            desk: None,
            override_: None,
        }
    }

    pub(crate) fn gate(verdict: &str, reason: &str) -> Gate {
        Gate::from_status(status(verdict, reason), &Utc)
    }

    pub(crate) fn unreachable(error: TransportError) -> Gate {
        Gate::from_answer(Err(error), Path::new("/run/desk-gate/desk-gate.sock"), &Utc)
    }

    #[derive(serde::Deserialize)]
    struct Case {
        verdict: String,
        reason: String,
        tray: TrayState,
    }

    fn cases() -> Vec<Case> {
        serde_json::from_str(include_str!("../../fixtures/reasons.json")).unwrap()
    }

    // The fixture is shared with the frontend's tests, so the tray and the
    // window cannot come to read a reason differently.
    #[test]
    fn every_reason_in_the_fixture_gets_its_tray_state() {
        for case in cases() {
            assert_eq!(
                tray_state_of(&case.verdict, &case.reason),
                case.tray,
                "{} {}",
                case.verdict,
                case.reason
            );
        }
    }

    /// One of each reason the daemon can give. The match has no wildcard: a
    /// reason added to the daemon stops this compiling until it is here, and
    /// then the test below wants it in the fixture.
    fn every_reason() -> Vec<Reason> {
        let all = vec![
            Reason::MemoryUnreadable,
            Reason::MemoryLow { floor_mib: 8192 },
            Reason::GpuCooldown,
            Reason::Override { until: None },
            Reason::Override {
                until: Some("19:30".to_string()),
            },
            Reason::SessionUnreadable,
            Reason::NoSession,
            Reason::Locked,
            Reason::Background {
                id: "3".to_string(),
            },
            Reason::Idle { minutes: 10 },
            Reason::InUse {
                id: "3".to_string(),
            },
        ];
        for reason in &all {
            match reason {
                Reason::MemoryUnreadable
                | Reason::MemoryLow { .. }
                | Reason::GpuCooldown
                | Reason::Override { .. }
                | Reason::SessionUnreadable
                | Reason::NoSession
                | Reason::Locked
                | Reason::Background { .. }
                | Reason::Idle { .. }
                | Reason::InUse { .. } => {}
            }
        }
        all
    }

    #[test]
    fn the_fixture_has_every_reason_the_daemon_can_give() {
        let known: Vec<String> = cases().into_iter().map(|case| case.reason).collect();
        for reason in every_reason() {
            assert!(
                known.contains(&reason.to_string()),
                "fixtures/reasons.json lacks '{reason}'"
            );
        }
        assert!(known.contains(&desk_gate::state::STOPPED.to_string()));
    }

    #[test]
    fn only_the_memory_floor_and_the_gpu_cooldown_are_safety_rules() {
        let safety: Vec<String> = every_reason()
            .iter()
            .map(ToString::to_string)
            .filter(|reason| is_safety(reason))
            .collect();
        assert_eq!(
            safety,
            [
                "unable to read available memory",
                "available memory below 8192 MiB",
                "GPU reset cooldown"
            ]
        );
        assert!(!is_safety("available memory below 8192 MiB or so"));
        assert!(!is_safety("8192"));
    }

    #[test]
    fn an_override_is_recognised_with_and_without_its_end() {
        assert!(is_override("override"));
        assert!(is_override("override until 19:30"));
        assert!(!is_override("override until"));
        assert!(!is_override("overridden"));
        assert!(!is_override("session 3 in use"));
    }

    #[test]
    fn the_status_line_is_the_one_the_cli_prints() {
        let gate = gate("blocked", "session 2 in use");
        assert_eq!(
            gate.status_line(),
            "desk-gate: clients (192.0.2.10 ci-runner) blocked since Mon 09:12 - session 2 in use"
        );
        assert_eq!(gate.tray_state(), TrayState::Blocked);
    }

    #[test]
    fn a_gpu_cooldown_carries_its_times() {
        let mut status = status("blocked", "GPU reset cooldown");
        status.gpu_fault = Some(GpuFault {
            at: (NOW - 600) as f64,
            cooldown_seconds: 1800,
        });
        let Gate::Status { gpu_detail, .. } = Gate::from_status(status, &Utc) else {
            panic!("not a status");
        };
        assert_eq!(
            gpu_detail.as_deref(),
            Some("GPU reset at 09:02, cooling down until 09:32")
        );
    }

    #[test]
    fn a_daemon_that_cannot_be_reached_reads_as_the_cli_says() {
        for (error, cause) in [
            (TransportError::NotRunning, Cause::NotRunning),
            (TransportError::NotPermitted, Cause::NotPermitted),
        ] {
            let gate = unreachable(error);
            assert_eq!(gate.status_line(), NOT_RUNNING);
            assert_eq!(gate.tray_state(), TrayState::Unreachable);
            assert!(matches!(gate, Gate::Unreachable { cause: c, .. } if c == cause));
        }
        let gate = unreachable(TransportError::Failed(
            "the daemon did not answer in time".to_string(),
        ));
        assert_eq!(
            gate.status_line(),
            "desk-gate: the daemon did not answer in time"
        );
    }

    #[test]
    fn an_answer_without_a_verdict_is_shown_as_the_daemon_worded_it() {
        let gate = Gate::from_answer(
            Ok(Response::error("no state yet")),
            Path::new("/nowhere"),
            &Utc,
        );
        assert_eq!(
            gate,
            Gate::Refused {
                message: "no state yet".to_string(),
                status_line: "desk-gate: no state yet".to_string(),
            }
        );
        assert_eq!(gate.tray_state(), TrayState::Unreachable);
    }

    #[test]
    fn the_override_comes_from_the_status_or_failing_that_the_reason() {
        assert_eq!(gate("blocked", "session 2 in use").override_(), None);
        // A daemon that does not report the override still names it.
        assert_eq!(
            gate("allowed", "override until 19:30").override_(),
            Some(OverrideStatus {
                mode: Mode::Allow,
                until: None
            })
        );
        assert_eq!(
            gate("blocked", "override").override_().unwrap().mode,
            Mode::Block
        );
        // Behind a safety rule only the status can say.
        assert_eq!(gate("blocked", "GPU reset cooldown").override_(), None);
        let mut waiting = status("blocked", "GPU reset cooldown");
        waiting.override_ = Some(OverrideStatus {
            mode: Mode::Allow,
            until: Some(NOW + 60),
        });
        assert_eq!(
            Gate::from_status(waiting, &Utc).override_().unwrap().until,
            Some(NOW + 60)
        );
    }

    #[test]
    fn the_history_keeps_changes_of_state_newest_first() {
        let shared = Shared::default();
        assert_eq!(shared.snapshot().gate, None);
        assert!(shared.observe(gate("blocked", "session 2 in use"), NOW));
        // The same answer again changes nothing.
        assert!(!shared.observe(gate("blocked", "session 2 in use"), NOW + 2));
        assert!(shared.observe(gate("allowed", "session locked"), NOW + 4));
        assert!(shared.observe(unreachable(TransportError::NotRunning), NOW + 6));
        let state = shared.snapshot();
        assert_eq!(state.checked_at, NOW + 6);
        assert_eq!(
            state
                .history
                .iter()
                .map(|change| (change.at, change.gate.tray_state()))
                .collect::<Vec<_>>(),
            [
                (NOW + 6, TrayState::Unreachable),
                (NOW + 4, TrayState::Allowed),
                (NOW, TrayState::Blocked)
            ]
        );
    }

    #[test]
    fn a_detail_that_changes_updates_the_view_without_a_history_entry() {
        let shared = Shared::default();
        shared.observe(gate("blocked", "GPU reset cooldown"), NOW);
        let mut later = status("blocked", "GPU reset cooldown");
        later.override_ = Some(OverrideStatus {
            mode: Mode::Allow,
            until: None,
        });
        assert!(shared.observe(Gate::from_status(later, &Utc), NOW + 2));
        assert_eq!(shared.snapshot().history.len(), 1);
    }

    #[test]
    fn the_history_is_bounded() {
        let shared = Shared::default();
        for n in 0..(HISTORY as u64 + 5) {
            shared.observe(gate("blocked", &format!("session {n} in use")), NOW + n);
        }
        let history = shared.snapshot().history;
        assert_eq!(history.len(), HISTORY);
        assert_eq!(history[0].at, NOW + HISTORY as u64 + 4);
    }

    // The window's tests read the same file, so the two sides agree on the
    // shape of what crosses between them.
    #[test]
    fn the_window_is_sent_what_the_fixture_shows() {
        let shared = Shared::default();
        shared.observe(unreachable(TransportError::NotRunning), NOW - 120);
        shared.observe(
            Gate::from_answer(
                Ok(Response::error("no state yet")),
                Path::new("/nowhere"),
                &Utc,
            ),
            NOW - 60,
        );
        let mut cooling = status("blocked", "GPU reset cooldown");
        cooling.since = NOW - 30;
        cooling.gpu_fault = Some(GpuFault {
            at: (NOW - 30) as f64,
            cooldown_seconds: 1800,
        });
        cooling.override_ = Some(OverrideStatus {
            mode: Mode::Allow,
            until: Some(NOW + 3600),
        });
        shared.observe(Gate::from_status(cooling, &Utc), NOW);
        let sent = serde_json::to_string_pretty(&shared.snapshot()).unwrap() + "\n";
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures/app-state.json");
        if std::env::var_os("DESK_GATE_WRITE_FIXTURES").is_some() {
            std::fs::write(path, &sent).unwrap();
        }
        // The fixture is Linux's. The one thing Windows says differently is
        // the hint in the not-running line.
        let fixture = std::fs::read_to_string(path).unwrap();
        #[cfg(windows)]
        let fixture = fixture.replace(
            "desk-gate: watcher not running; clients blocked (if the table is loaded: sudo nft list table inet desk_gate)",
            NOT_RUNNING,
        );
        assert_eq!(
            fixture, sent,
            "fixtures/app-state.json is out of date: run the tests once with DESK_GATE_WRITE_FIXTURES=1"
        );
    }
}
