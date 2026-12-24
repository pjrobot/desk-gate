//! The state file and the status line.
//!
//! `/run/desk-gate/state` is one line, `<allowed|blocked> <since> <reason>`,
//! and is an interface: other tools read it. Its format and its reason
//! strings are the bash version's, unchanged.

use crate::clock::LocalTime;
use crate::decide::Verdict;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub verdict: Verdict,
    /// Epoch seconds since when the verdict has held.
    pub since: u64,
    pub reason: String,
}

impl State {
    /// The line as it is written to the state file, without the newline.
    pub fn line(&self) -> String {
        format!("{} {} {}", self.verdict.past(), self.since, self.reason)
    }

    pub fn parse(line: &str) -> Option<Self> {
        let mut fields = line.trim_end_matches('\n').splitn(3, ' ');
        let verdict = match fields.next()? {
            "allowed" => Verdict::Allow,
            "blocked" => Verdict::Block,
            _ => return None,
        };
        let since = fields.next()?.parse().ok()?;
        let reason = fields.next()?.to_string();
        Some(Self {
            verdict,
            since,
            reason,
        })
    }

    /// What `desk-gate status` prints:
    /// `desk-gate: clients (192.0.2.10) blocked since Mon 09:12 - session 2 in use`.
    pub fn status_line(&self, clients: &str, time: &dyn LocalTime) -> String {
        format!(
            "desk-gate: clients ({clients}) {} since {} - {}",
            self.verdict.past(),
            time.day_hhmm(self.since),
            self.reason
        )
    }
}

/// What the state file says once the daemon has stopped.
pub const STOPPED: &str = "watcher stopped";

/// What `status` prints when the daemon can't be reached. On Linux it is
/// 0.1's line, to the letter. Windows has had no 0.1 and has no `nft`, so
/// there the hint is its own; the line up to the bracket is the same.
#[cfg(not(windows))]
pub const NOT_RUNNING: &str = "desk-gate: watcher not running; clients blocked (if the table is loaded: sudo nft list table inet desk_gate)";
#[cfg(windows)]
pub const NOT_RUNNING: &str =
    "desk-gate: watcher not running; clients blocked (if the filters are loaded: desk-gate probe)";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::Utc;

    // cli.bats: "the state file is '<allowed|blocked> <since> <reason>'".
    #[test]
    fn the_state_line_is_verdict_since_reason() {
        let state = State {
            verdict: Verdict::Block,
            since: 1_797_844_320,
            reason: "session 2 in use".to_string(),
        };
        assert_eq!(state.line(), "blocked 1797844320 session 2 in use");
        assert_eq!(State::parse(&state.line()), Some(state));
    }

    // cli.bats: "an allow override reads 'allowed <since> override' in the state file".
    #[test]
    fn an_allow_override_reads_allowed_since_override() {
        let state = State {
            verdict: Verdict::Allow,
            since: 7,
            reason: "override".to_string(),
        };
        assert_eq!(state.line(), "allowed 7 override");
    }

    // cli.bats: "status reads the state file".
    #[test]
    fn the_status_line_names_the_clients() {
        let state = State::parse("blocked 1797844320 session 2 in use\n").unwrap();
        assert_eq!(
            state.status_line("192.0.2.10", &Utc),
            "desk-gate: clients (192.0.2.10) blocked since Mon 09:12 - session 2 in use"
        );
    }

    #[test]
    fn a_malformed_line_is_not_a_state() {
        assert_eq!(State::parse(""), None);
        assert_eq!(State::parse("open 12 whatever"), None);
        assert_eq!(State::parse("blocked soon whatever"), None);
        assert_eq!(State::parse("blocked 12"), None);
    }
}
