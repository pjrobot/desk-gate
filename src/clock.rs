//! Wall-clock time, and how it is shown to a person.
//!
//! The decision and the log lines print local times (`override until 17:30`,
//! `since Mon 09:12`). They take a [`LocalTime`] so that tests can pin the
//! time zone and nothing in the pure layer reads the system's.

use std::time::{SystemTime, UNIX_EPOCH};

/// Formats epoch seconds as local time.
pub trait LocalTime {
    /// `HH:MM`, as `date +%H:%M`.
    fn hhmm(&self, epoch: u64) -> String;
    /// `Mon HH:MM`, as `date '+%a %H:%M'`.
    fn day_hhmm(&self, epoch: u64) -> String;
}

/// The machine's own time zone.
pub struct SystemZone(jiff::tz::TimeZone);

impl SystemZone {
    pub fn new() -> Self {
        Self(jiff::tz::TimeZone::system())
    }

    fn format(&self, epoch: u64, format: &str) -> String {
        let seconds = i64::try_from(epoch).unwrap_or(i64::MAX);
        match jiff::Timestamp::from_second(seconds) {
            Ok(at) => at
                .to_zoned_datetime(self.0.clone())
                .strftime(format)
                .to_string(),
            Err(_) => "??:??".to_string(),
        }
    }
}

impl Default for SystemZone {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalTime for SystemZone {
    fn hhmm(&self, epoch: u64) -> String {
        self.format(epoch, "%H:%M")
    }

    fn day_hhmm(&self, epoch: u64) -> String {
        self.format(epoch, "%a %H:%M")
    }
}

/// UTC, for tests.
pub struct Utc;

impl LocalTime for Utc {
    fn hhmm(&self, epoch: u64) -> String {
        SystemZone(jiff::tz::TimeZone::UTC).hhmm(epoch)
    }

    fn day_hhmm(&self, epoch: u64) -> String {
        SystemZone(jiff::tz::TimeZone::UTC).day_hhmm(epoch)
    }
}

/// Seconds since the epoch, now.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_as_date_does() {
        // 2026-12-21 09:12:00 UTC, a Monday.
        let at = 1_797_844_320;
        assert_eq!(Utc.hhmm(at), "09:12");
        assert_eq!(Utc.day_hhmm(at), "Mon 09:12");
    }
}
