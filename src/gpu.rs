//! GPU faults in the kernel log, and the cooldown that follows one.
//!
//! Only amdgpu is matched: a ring timeout, an MES failure or the start of a
//! GPU reset. On any other GPU nothing here ever triggers.

use crate::clock::LocalTime;

/// The time of the amdgpu fault `line` reports, if it reports one.
///
/// `line` is a kernel log line as `journalctl -o short-unix` prints it:
/// epoch seconds (with a fraction), then the message.
pub fn fault_time(line: &str) -> Option<f64> {
    if !line.contains("amdgpu") || !is_fault(line) {
        return None;
    }
    let stamp = line.split(' ').next()?;
    let mut parts = stamp.splitn(2, '.');
    let whole = parts.next()?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || parts.next().is_some_and(|fraction| !digits(fraction)) {
        return None;
    }
    stamp.parse().ok()
}

// ring.*timeout | MES<space>failed | GPU<space>reset<space>begin
fn is_fault(line: &str) -> bool {
    if let Some(at) = line.find("ring")
        && line[at..].contains("timeout")
    {
        return true;
    }
    words_follow(line, &["MES", "failed"]) || words_follow(line, &["GPU", "reset", "begin"])
}

/// Whether `words` appear in `line` in a row, one whitespace character apart.
fn words_follow(line: &str, words: &[&str]) -> bool {
    line.match_indices(words[0]).any(|(at, _)| {
        let mut rest = &line[at + words[0].len()..];
        words[1..].iter().all(|word| {
            let mut chars = rest.chars();
            let spaced = chars.next().is_some_and(char::is_whitespace);
            let after = chars.as_str();
            if spaced && after.starts_with(word) {
                rest = &after[word.len()..];
                true
            } else {
                false
            }
        })
    })
}

/// The later of two fault times: only a newer event moves the cooldown.
pub fn newest(known: Option<f64>, seen: Option<f64>) -> Option<f64> {
    match (known, seen) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Whether a fault at `fault` still holds the gate shut at `now`.
pub fn cooling(fault: Option<f64>, now: u64, cooldown_seconds: u64) -> bool {
    fault.is_some_and(|at| at > 0.0 && (now as f64) < at + cooldown_seconds as f64)
}

/// `GPU reset at 14:02, cooling down until 14:32`.
pub fn detail(fault: f64, cooldown_seconds: u64, time: &dyn LocalTime) -> String {
    let until = (fault + cooldown_seconds as f64).round() as u64;
    format!(
        "GPU reset at {}, cooling down until {}",
        time.hhmm(fault as u64),
        time.hhmm(until)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::Utc;

    // decide.bats: "only amdgpu reset lines count, and only a newer one moves the cooldown".
    #[test]
    fn only_amdgpu_reset_lines_count() {
        assert_eq!(fault_time("100.5 kernel: nouveau ring gfx timeout"), None);
        assert_eq!(
            fault_time("200.5 kernel: amdgpu: ring gfx_0.0.0 timeout"),
            Some(200.5)
        );
        assert_eq!(
            fault_time("150.0 kernel: amdgpu: GPU reset begin!"),
            Some(150.0)
        );
        assert_eq!(fault_time("300.0 kernel: amdgpu: something harmless"), None);
        assert_eq!(
            fault_time("17.25 host kernel: amdgpu 0000:03:00.0: MES failed to respond"),
            Some(17.25)
        );
        assert_eq!(
            fault_time("42 kernel: amdgpu: GPU\treset\tbegin"),
            Some(42.0)
        );
    }

    #[test]
    fn a_line_without_an_epoch_stamp_is_ignored() {
        assert_eq!(
            fault_time("Dec 21 09:12:00 kernel: amdgpu: GPU reset begin!"),
            None
        );
        assert_eq!(fault_time("1.2.3 kernel: amdgpu: GPU reset begin!"), None);
        assert_eq!(fault_time(".5 kernel: amdgpu: GPU reset begin!"), None);
        assert_eq!(fault_time("amdgpu: GPU reset begin!"), None);
    }

    #[test]
    fn near_misses_are_not_faults() {
        assert_eq!(fault_time("5.0 kernel: amdgpu: GPU reset succeeded"), None);
        assert_eq!(fault_time("5.0 kernel: amdgpu: MES  failed"), None);
        assert_eq!(fault_time("5.0 kernel: amdgpu: timeout on ring"), None);
    }

    #[test]
    fn only_a_newer_event_moves_the_cooldown() {
        let mut last = None;
        for line in [
            "100.5 kernel: nouveau ring gfx timeout",
            "200.5 kernel: amdgpu: ring gfx_0.0.0 timeout",
            "150.0 kernel: amdgpu: GPU reset begin!",
            "300.0 kernel: amdgpu: something harmless",
        ] {
            last = newest(last, fault_time(line));
        }
        assert_eq!(last, Some(200.5));
    }

    #[test]
    fn the_cooldown_ends() {
        assert!(cooling(Some(1000.5), 1060, 1800));
        assert!(cooling(Some(1000.0), 2799, 1800));
        assert!(!cooling(Some(1000.0), 2800, 1800));
        assert!(!cooling(Some(0.0), 10, 1800));
        assert!(!cooling(None, 10, 1800));
    }

    #[test]
    fn the_detail_says_when_it_ends() {
        // 14:02:10 UTC on some day, half-hour cooldown.
        let fault = 86_400.0 * 20_000.0 + 14.0 * 3600.0 + 130.0;
        assert_eq!(
            detail(fault, 1800, &Utc),
            "GPU reset at 14:02, cooling down until 14:32"
        );
    }
}
