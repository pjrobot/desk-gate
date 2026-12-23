//! The words in the tray's menu, as plain functions of the gate and the time.

use desk_gate::clock::LocalTime;
use desk_gate::decide::Mode;

use crate::gate::{Cause, Gate, TrayState};

/// What the two lines at the top of the menu say, and which entries work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuText {
    /// The sentence `desk-gate status` prints, without the program's name.
    pub status: String,
    /// Whether the gate is deciding by itself, overridden, or out of reach.
    pub mode: String,
    /// The daemon can be asked for an override.
    pub can_override: bool,
    /// There is, or may be, an override to drop.
    pub can_go_automatic: bool,
}

/// `42 min left`, `1 h 5 min left`: how long until `until`.
pub fn time_left(until: u64, now: u64) -> String {
    let minutes = until.saturating_sub(now).div_ceil(60);
    match (minutes / 60, minutes % 60) {
        (0, 0) => "ending now".to_string(),
        (0, minutes) => format!("{minutes} min left"),
        (hours, 0) => format!("{hours} h left"),
        (hours, minutes) => format!("{hours} h {minutes} min left"),
    }
}

pub fn menu_text(gate: Option<&Gate>, now: u64, time: &dyn LocalTime) -> MenuText {
    let Some(gate) = gate else {
        return MenuText {
            status: "Asking the daemon…".to_string(),
            mode: "Not known yet".to_string(),
            can_override: false,
            can_go_automatic: false,
        };
    };
    let line = gate.status_line();
    let status = line.strip_prefix("desk-gate: ").unwrap_or(line).to_string();
    let mode = match gate {
        Gate::Unreachable { cause, .. } => match cause {
            Cause::NotRunning => "The daemon is not running",
            Cause::NotPermitted => "This account may not reach the daemon",
            Cause::Failed => "The daemon is not answering",
        }
        .to_string(),
        Gate::Refused { .. } => "The daemon has no verdict yet".to_string(),
        Gate::Status { .. } => {
            let safety = gate.tray_state() == TrayState::Safety;
            match gate.override_() {
                Some(over) if safety && over.mode == Mode::Allow => {
                    "Safety rule in force: your allow is waiting".to_string()
                }
                Some(over) => {
                    let doing = match over.mode {
                        Mode::Allow => "allowing",
                        Mode::Block => "blocking",
                    };
                    match over.until {
                        Some(until) => format!(
                            "Override: {doing} until {} ({})",
                            time.hhmm(until),
                            time_left(until, now)
                        ),
                        None => format!("Override: {doing}"),
                    }
                }
                None if safety => "Safety rule in force: an allow would wait".to_string(),
                None => "Automatic".to_string(),
            }
        }
    };
    let reachable = matches!(gate, Gate::Status { .. });
    MenuText {
        status,
        mode,
        can_override: reachable,
        // A daemon that does not report overrides may hold one behind a
        // safety rule, so the way back stays open there.
        can_go_automatic: reachable
            && (gate.override_().is_some() || gate.tray_state() == TrayState::Safety),
    }
}

#[cfg(test)]
mod tests {
    use desk_gate::clock::Utc;
    use desk_gate::protocol::OverrideStatus;

    use super::*;
    use crate::gate::tests::{NOW, gate, status, unreachable};
    use crate::transport::TransportError;

    fn text(gate: &Gate) -> MenuText {
        menu_text(Some(gate), NOW, &Utc)
    }

    fn overridden(verdict: &str, reason: &str, mode: Mode, until: Option<u64>) -> Gate {
        let mut status = status(verdict, reason);
        status.override_ = Some(OverrideStatus { mode, until });
        Gate::from_status(status, &Utc)
    }

    #[test]
    fn time_left_is_in_whole_minutes_rounded_up() {
        assert_eq!(time_left(NOW + 1, NOW), "1 min left");
        assert_eq!(time_left(NOW + 42 * 60, NOW), "42 min left");
        assert_eq!(time_left(NOW + 3600, NOW), "1 h left");
        assert_eq!(time_left(NOW + 3900, NOW), "1 h 5 min left");
        assert_eq!(time_left(NOW, NOW), "ending now");
        assert_eq!(time_left(NOW - 5, NOW), "ending now");
    }

    #[test]
    fn deciding_by_itself_reads_automatic() {
        let text = text(&gate("blocked", "session 2 in use"));
        assert_eq!(
            text.status,
            "clients (192.0.2.10 ci-runner) blocked since Mon 09:12 - session 2 in use"
        );
        assert_eq!(text.mode, "Automatic");
        assert!(text.can_override);
        assert!(!text.can_go_automatic);
    }

    #[test]
    fn an_override_says_which_way_and_how_long() {
        let allow = overridden(
            "allowed",
            "override until 09:54",
            Mode::Allow,
            Some(NOW + 42 * 60),
        );
        assert_eq!(
            text(&allow).mode,
            "Override: allowing until 09:54 (42 min left)"
        );
        assert!(text(&allow).can_go_automatic);
        let block = overridden("blocked", "override", Mode::Block, None);
        assert_eq!(text(&block).mode, "Override: blocking");
    }

    #[test]
    fn an_override_from_a_daemon_that_does_not_report_it_is_still_named() {
        let text = text(&gate("allowed", "override until 09:54"));
        assert_eq!(text.mode, "Override: allowing");
        assert!(text.can_go_automatic);
    }

    #[test]
    fn a_safety_rule_says_that_an_allow_waits() {
        let waiting = overridden("blocked", "GPU reset cooldown", Mode::Allow, None);
        assert_eq!(
            text(&waiting).mode,
            "Safety rule in force: your allow is waiting"
        );
        let unknown = text(&gate("blocked", "available memory below 8192 MiB"));
        assert_eq!(unknown.mode, "Safety rule in force: an allow would wait");
        assert!(unknown.can_go_automatic);
        // A block is not held back by a safety rule: it agrees with it.
        let block = overridden("blocked", "GPU reset cooldown", Mode::Block, None);
        assert_eq!(text(&block).mode, "Override: blocking");
    }

    #[test]
    fn out_of_reach_nothing_can_be_asked() {
        for (error, mode) in [
            (TransportError::NotRunning, "The daemon is not running"),
            (
                TransportError::NotPermitted,
                "This account may not reach the daemon",
            ),
            (
                TransportError::Failed("no".to_string()),
                "The daemon is not answering",
            ),
        ] {
            let text = text(&unreachable(error));
            assert_eq!(text.mode, mode);
            assert!(!text.can_override && !text.can_go_automatic);
        }
        let first = menu_text(None, NOW, &Utc);
        assert!(!first.can_override);
    }
}
