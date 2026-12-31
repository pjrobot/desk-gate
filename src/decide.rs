//! The decision: should the gated clients be let in, and why.
//!
//! [`decide`] is a pure function. Everything it needs (the session, the
//! override, memory, the last GPU fault, the time) is passed in, and it
//! returns the verdict and the reason. Nothing here reads the machine, so the
//! same logic serves every platform and is tested without privileges.
//!
//! Order matters and is an invariant: the memory floor and the GPU-fault
//! cooldown come before overrides, so an `allow` never gets past them.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::clock::LocalTime;
use crate::gpu;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Block,
}

impl Verdict {
    /// `allowed` or `blocked`: the first field of the state file.
    pub fn past(self) -> &'static str {
        match self {
            Verdict::Allow => "allowed",
            Verdict::Block => "blocked",
        }
    }
}

/// What an override asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Allow,
    Block,
}

impl Mode {
    pub fn word(self) -> &'static str {
        match self {
            Mode::Allow => "allow",
            Mode::Block => "block",
        }
    }
}

/// `desk-gate allow` or `desk-gate block`, until `expiry` (epoch seconds; 0 is
/// until `auto` or a reboot).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Override {
    pub mode: Mode,
    pub expiry: u64,
}

/// The graphical session at the desk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub locked: bool,
    /// On screen, not switched away from.
    pub foreground: bool,
    /// The session's own agent reports no input for the configured time.
    /// False when no agent is connected: an unlocked session then counts as in
    /// use.
    pub idle: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Desk {
    /// The session state could not be read. Blocks: fail closed.
    Unreadable,
    /// Nobody is logged in to a graphical session.
    Empty,
    Session(Session),
}

/// The settings the decision depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub min_mem_mib: u64,
    pub mem_resume_margin_mib: u64,
    pub gpu_cooldown_seconds: u64,
    pub idle_minutes: u64,
}

#[derive(Debug, Clone)]
pub struct Inputs<'a> {
    /// Epoch seconds.
    pub now: u64,
    /// Available memory in MiB; `None` when it could not be read.
    pub memory_mib: Option<u64>,
    /// Whether the previous verdict was a low-memory block.
    pub memory_blocked: bool,
    /// Epoch seconds of the most recent GPU fault.
    pub gpu_fault: Option<f64>,
    pub override_: Option<Override>,
    pub desk: &'a Desk,
    pub limits: Limits,
}

/// Why the verdict is what it is. `Display` gives the text of the state
/// file's third field, which other tools parse: changing one is a breaking
/// change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    MemoryUnreadable,
    MemoryLow { floor_mib: u64 },
    GpuCooldown,
    Override { until: Option<String> },
    SessionUnreadable,
    NoSession,
    Locked,
    Background { id: String },
    Idle { minutes: u64 },
    InUse { id: String },
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::MemoryUnreadable => write!(f, "unable to read available memory"),
            Reason::MemoryLow { floor_mib } => {
                write!(f, "available memory below {floor_mib} MiB")
            }
            Reason::GpuCooldown => write!(f, "GPU reset cooldown"),
            Reason::Override { until: None } => write!(f, "override"),
            Reason::Override { until: Some(until) } => write!(f, "override until {until}"),
            Reason::SessionUnreadable => write!(f, "unable to read session state"),
            Reason::NoSession => write!(f, "no graphical session"),
            Reason::Locked => write!(f, "session locked"),
            Reason::Background { id } => write!(f, "session {id} not in the foreground"),
            Reason::Idle { minutes } => write!(f, "idle for {minutes}+ min"),
            Reason::InUse { id } => write!(f, "session {id} in use"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub verdict: Verdict,
    pub reason: Reason,
    /// An override that had run out when the decision reached it. The caller
    /// drops it and says so.
    pub expired_override: Option<Mode>,
}

impl Decision {
    fn new(verdict: Verdict, reason: Reason) -> Self {
        Self {
            verdict,
            reason,
            expired_override: None,
        }
    }
}

pub fn decide(inputs: &Inputs<'_>, time: &dyn LocalTime) -> Decision {
    use Verdict::{Allow, Block};
    let limits = inputs.limits;

    // An emergency floor, whatever the session or an override says. Once it
    // has blocked, it holds until memory is above the floor plus the margin,
    // so the gate doesn't flap. At 0 it is off, and memory isn't looked at.
    if limits.min_mem_mib != 0 {
        let Some(memory) = inputs.memory_mib else {
            return Decision::new(Block, Reason::MemoryUnreadable);
        };
        let resume_at = limits
            .min_mem_mib
            .saturating_add(limits.mem_resume_margin_mib);
        if (inputs.memory_blocked && memory <= resume_at) || memory < limits.min_mem_mib {
            return Decision::new(
                Block,
                Reason::MemoryLow {
                    floor_mib: limits.min_mem_mib,
                },
            );
        }
    }

    if gpu::cooling(inputs.gpu_fault, inputs.now, limits.gpu_cooldown_seconds) {
        return Decision::new(Block, Reason::GpuCooldown);
    }

    let mut expired_override = None;
    if let Some(over) = inputs.override_ {
        if over.expiry != 0 && inputs.now >= over.expiry {
            expired_override = Some(over.mode);
        } else {
            let until = (over.expiry != 0).then(|| time.hhmm(over.expiry));
            let verdict = match over.mode {
                Mode::Allow => Allow,
                Mode::Block => Block,
            };
            return Decision::new(verdict, Reason::Override { until });
        }
    }

    let (verdict, reason) = desk_alone(inputs.desk, &limits);
    Decision {
        verdict,
        reason,
        expired_override,
    }
}

/// What the desk says by itself: the verdict when no safety block and no
/// override comes before it. The daemon reports it beside its verdict, so
/// that a tool holding an override can still see whether anyone is there.
pub fn desk_alone(desk: &Desk, limits: &Limits) -> (Verdict, Reason) {
    use Verdict::{Allow, Block};
    match desk {
        Desk::Unreadable => (Block, Reason::SessionUnreadable),
        Desk::Empty => (Allow, Reason::NoSession),
        Desk::Session(session) if session.locked => (Allow, Reason::Locked),
        Desk::Session(session) if !session.foreground => (
            Allow,
            Reason::Background {
                id: session.id.clone(),
            },
        ),
        Desk::Session(session) if session.idle => (
            Allow,
            Reason::Idle {
                minutes: limits.idle_minutes,
            },
        ),
        Desk::Session(session) => (
            Block,
            Reason::InUse {
                id: session.id.clone(),
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    //! Each rule, and which comes first where two apply.

    use super::*;
    use crate::clock::Utc;

    const NOW: u64 = 1_797_844_320; // Mon 09:12 UTC

    fn limits() -> Limits {
        Limits {
            min_mem_mib: 8192,
            mem_resume_margin_mib: 2048,
            gpu_cooldown_seconds: 1800,
            idle_minutes: 10,
        }
    }

    fn session() -> Session {
        Session {
            id: "2".to_string(),
            locked: false,
            foreground: true,
            idle: false,
        }
    }

    fn in_use() -> Desk {
        Desk::Session(session())
    }

    fn inputs(desk: &Desk) -> Inputs<'_> {
        Inputs {
            now: NOW,
            memory_mib: Some(32_768),
            memory_blocked: false,
            gpu_fault: None,
            override_: None,
            desk,
            limits: limits(),
        }
    }

    /// `allow <reason>` or `block <reason>`, as the bash `decide` echoed.
    fn said(inputs: &Inputs<'_>) -> String {
        let decision = decide(inputs, &Utc);
        let word = match decision.verdict {
            Verdict::Allow => "allow",
            Verdict::Block => "block",
        };
        format!("{word} {}", decision.reason)
    }

    #[test]
    fn an_active_unlocked_session_that_is_not_idle_blocks() {
        assert_eq!(said(&inputs(&in_use())), "block session 2 in use");
    }

    #[test]
    fn no_graphical_session_allows() {
        assert_eq!(said(&inputs(&Desk::Empty)), "allow no graphical session");
    }

    #[test]
    fn a_locked_session_allows() {
        let desk = Desk::Session(Session {
            locked: true,
            ..session()
        });
        assert_eq!(said(&inputs(&desk)), "allow session locked");
    }

    #[test]
    fn a_session_switched_away_from_allows() {
        let desk = Desk::Session(Session {
            foreground: false,
            ..session()
        });
        assert_eq!(
            said(&inputs(&desk)),
            "allow session 2 not in the foreground"
        );
    }

    #[test]
    fn an_idle_session_allows() {
        let desk = Desk::Session(Session {
            idle: true,
            ..session()
        });
        let mut inputs = inputs(&desk);
        inputs.limits.idle_minutes = 7;
        assert_eq!(said(&inputs), "allow idle for 7+ min");
    }

    #[test]
    fn an_allow_override_wins_over_a_session_in_use() {
        let desk = in_use();
        let mut inputs = inputs(&desk);
        inputs.override_ = Some(Override {
            mode: Mode::Allow,
            expiry: 0,
        });
        assert_eq!(said(&inputs), "allow override");
    }

    #[test]
    fn a_block_override_wins_over_a_locked_session_and_says_until_when() {
        let desk = Desk::Session(Session {
            locked: true,
            ..session()
        });
        let mut inputs = inputs(&desk);
        inputs.override_ = Some(Override {
            mode: Mode::Block,
            expiry: NOW + 3600,
        });
        assert_eq!(said(&inputs), "block override until 10:12");
    }

    #[test]
    fn an_expired_override_is_reported_and_the_session_decides() {
        let desk = in_use();
        let mut inputs = inputs(&desk);
        inputs.override_ = Some(Override {
            mode: Mode::Allow,
            expiry: NOW - 1,
        });
        let decision = decide(&inputs, &Utc);
        assert_eq!(decision.verdict, Verdict::Block);
        assert_eq!(decision.reason.to_string(), "session 2 in use");
        assert_eq!(decision.expired_override, Some(Mode::Allow));

        // It runs out at the expiry itself, not a second later.
        inputs.override_ = Some(Override {
            mode: Mode::Allow,
            expiry: NOW,
        });
        assert_eq!(decide(&inputs, &Utc).expired_override, Some(Mode::Allow));
    }

    #[test]
    fn available_memory_under_the_floor_blocks_even_with_an_allow_override() {
        let desk = in_use();
        let mut inputs = inputs(&desk);
        inputs.memory_mib = Some(8000);
        inputs.override_ = Some(Override {
            mode: Mode::Allow,
            expiry: 0,
        });
        assert_eq!(said(&inputs), "block available memory below 8192 MiB");
    }

    #[test]
    fn after_a_memory_block_the_gate_stays_shut_until_the_floor_plus_the_margin() {
        let desk = Desk::Empty;
        let mut inputs = inputs(&desk);
        inputs.memory_mib = Some(10_000);
        inputs.memory_blocked = true;
        assert_eq!(said(&inputs), "block available memory below 8192 MiB");
        inputs.memory_blocked = false;
        assert_eq!(said(&inputs), "allow no graphical session");
        inputs.memory_mib = Some(10_241);
        inputs.memory_blocked = true;
        assert_eq!(said(&inputs), "allow no graphical session");
        // Exactly the floor plus the margin is still held.
        inputs.memory_mib = Some(10_240);
        assert_eq!(said(&inputs), "block available memory below 8192 MiB");
    }

    #[test]
    fn unreadable_memory_fails_closed() {
        let desk = Desk::Empty;
        let mut inputs = inputs(&desk);
        inputs.memory_mib = None;
        assert_eq!(said(&inputs), "block unable to read available memory");
    }

    #[test]
    fn a_floor_of_0_is_off_even_after_a_memory_block_or_with_memory_unreadable() {
        let desk = Desk::Empty;
        let mut inputs = inputs(&desk);
        inputs.limits.min_mem_mib = 0;
        for memory_mib in [Some(0), Some(2048), None] {
            inputs.memory_mib = memory_mib;
            for memory_blocked in [false, true] {
                inputs.memory_blocked = memory_blocked;
                assert_eq!(said(&inputs), "allow no graphical session");
            }
        }
    }

    #[test]
    fn a_recent_gpu_reset_blocks_even_with_an_allow_override() {
        let desk = in_use();
        let mut inputs = inputs(&desk);
        inputs.gpu_fault = Some((NOW - 60) as f64 + 0.5);
        inputs.override_ = Some(Override {
            mode: Mode::Allow,
            expiry: 0,
        });
        assert_eq!(said(&inputs), "block GPU reset cooldown");
    }

    #[test]
    fn a_gpu_reset_older_than_the_cooldown_is_ignored() {
        let desk = Desk::Empty;
        let mut inputs = inputs(&desk);
        inputs.limits.gpu_cooldown_seconds = 60;
        inputs.gpu_fault = Some((NOW - 61) as f64);
        assert_eq!(said(&inputs), "allow no graphical session");
    }

    // Added by the port.

    #[test]
    fn an_unreadable_session_fails_closed() {
        assert_eq!(
            said(&inputs(&Desk::Unreadable)),
            "block unable to read session state"
        );
    }

    #[test]
    fn an_allow_override_still_wins_over_an_unreadable_session() {
        let desk = Desk::Unreadable;
        let mut inputs = inputs(&desk);
        inputs.override_ = Some(Override {
            mode: Mode::Allow,
            expiry: 0,
        });
        assert_eq!(said(&inputs), "allow override");
    }

    #[test]
    fn low_memory_comes_before_the_gpu_cooldown_and_both_before_a_block_override() {
        let desk = Desk::Empty;
        let mut inputs = inputs(&desk);
        inputs.override_ = Some(Override {
            mode: Mode::Block,
            expiry: 0,
        });
        inputs.gpu_fault = Some((NOW - 5) as f64);
        assert_eq!(said(&inputs), "block GPU reset cooldown");
        inputs.memory_mib = Some(1);
        assert_eq!(said(&inputs), "block available memory below 8192 MiB");
    }

    #[test]
    fn an_expired_override_is_left_alone_while_a_safety_block_holds() {
        // The override is looked at only once memory and the GPU have passed,
        // so it expires on the first tick after they clear.
        let desk = Desk::Empty;
        let mut inputs = inputs(&desk);
        inputs.memory_mib = Some(1);
        inputs.override_ = Some(Override {
            mode: Mode::Allow,
            expiry: NOW - 1,
        });
        assert_eq!(decide(&inputs, &Utc).expired_override, None);
    }

    #[test]
    fn locked_comes_before_background_and_idle() {
        let desk = Desk::Session(Session {
            locked: true,
            foreground: false,
            idle: true,
            ..session()
        });
        assert_eq!(said(&inputs(&desk)), "allow session locked");
        let desk = Desk::Session(Session {
            foreground: false,
            idle: true,
            ..session()
        });
        assert_eq!(
            said(&inputs(&desk)),
            "allow session 2 not in the foreground"
        );
    }
}
