//! The Linux [`IdleSource`]s, tried in this order:
//!
//! 1. Wayland's `ext-idle-notify-v1`, which KWin, wlroots compositors and
//!    others implement. The compositor tells us; nothing is polled.
//! 2. GNOME's `org.gnome.Mutter.IdleMonitor`, for Mutter before it gained
//!    the Wayland protocol, polled.
//! 3. X11's XScreenSaver extension, polled.
//!
//! logind's `IdleHint` is not used: not every desktop sets it.
//!
//! Whichever it is, [`inhibit`] keeps the desk in use while an application
//! inhibits idle in a way the source does not see.

mod inhibit;
mod mutter;
mod wayland;
mod x11;

use std::time::{Duration, Instant};

use crate::platform::{BackendError, IdleSource, Result};

/// The first source this session offers, told to report after `threshold`
/// without input.
pub fn open(threshold: Duration) -> Result<Box<dyn IdleSource>> {
    let source = open_source(threshold)?;
    let inhibitors = inhibit::Inhibitors::new();
    Ok(Box::new(inhibit::Inhibitable::new(
        source,
        threshold,
        move || inhibitors.held(),
    )))
}

fn open_source(threshold: Duration) -> Result<Box<dyn IdleSource>> {
    let mut tried = Vec::new();
    match wayland::ExtIdleNotify::open(threshold) {
        Ok(source) => return Ok(Box::new(source)),
        Err(e) => tried.push(format!("ext-idle-notify: {e}")),
    }
    match mutter::open(threshold) {
        Ok(source) => return Ok(Box::new(source)),
        Err(e) => tried.push(format!("Mutter IdleMonitor: {e}")),
    }
    match x11::open(threshold) {
        Ok(source) => return Ok(Box::new(source)),
        Err(e) => tried.push(format!("XScreenSaver: {e}")),
    }
    Err(BackendError(format!(
        "no idle source in this session ({})",
        tried.join("; ")
    )))
}

/// How soon to ask again while the person is idle. Their return has to shut
/// the gate promptly, so this is short.
const WHILE_IDLE: Duration = Duration::from_secs(1);

/// How long to sleep before asking a polled source again.
///
/// While idle, briefly. While active, until the earliest moment the threshold
/// could be reached if no more input came, so a desk in use costs a wake-up
/// about once per threshold, not once a second.
pub fn next_poll(idle_for: Duration, threshold: Duration) -> Duration {
    match threshold.checked_sub(idle_for) {
        None => WHILE_IDLE,
        Some(left) if left.is_zero() => WHILE_IDLE,
        Some(left) => left,
    }
}

/// An [`IdleSource`] over something that can only be asked "how long since
/// the last input?".
pub struct Polled<F> {
    name: &'static str,
    threshold: Duration,
    /// Time since the last input.
    idle_for: F,
    idle: bool,
}

impl<F: FnMut() -> Result<Duration>> Polled<F> {
    pub fn new(name: &'static str, threshold: Duration, mut idle_for: F) -> Result<Self> {
        // Asked once here, so a source that can't answer is found out when
        // it is opened and the next one gets its turn.
        let idle = idle_for()? >= threshold;
        Ok(Self {
            name,
            threshold,
            idle_for,
            idle,
        })
    }
}

impl<F: FnMut() -> Result<Duration>> IdleSource for Polled<F> {
    fn wait(&mut self, timeout: Duration) -> Result<bool> {
        let deadline = Instant::now() + timeout;
        loop {
            let idle_for = (self.idle_for)()?;
            let idle = idle_for >= self.threshold;
            if idle != self.idle {
                self.idle = idle;
                return Ok(idle);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(idle);
            }
            std::thread::sleep(next_poll(idle_for, self.threshold).min(left));
        }
    }

    fn name(&self) -> &'static str {
        self.name
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const THRESHOLD: Duration = Duration::from_secs(600);

    #[test]
    fn an_active_desk_is_asked_again_when_the_threshold_could_first_be_reached() {
        assert_eq!(next_poll(Duration::ZERO, THRESHOLD), THRESHOLD);
        assert_eq!(
            next_poll(Duration::from_secs(590), THRESHOLD),
            Duration::from_secs(10)
        );
    }

    #[test]
    fn an_idle_desk_is_asked_every_second() {
        assert_eq!(next_poll(THRESHOLD, THRESHOLD), WHILE_IDLE);
        assert_eq!(next_poll(Duration::from_secs(9000), THRESHOLD), WHILE_IDLE);
    }

    #[test]
    fn a_polled_source_reports_a_change_at_once_and_otherwise_at_the_timeout() {
        let idle_ms = Cell::new(0u64);
        let mut source = Polled::new("test", Duration::from_millis(50), || {
            Ok(Duration::from_millis(idle_ms.get()))
        })
        .unwrap();
        assert!(!source.wait(Duration::from_millis(5)).unwrap());
        idle_ms.set(60);
        let started = Instant::now();
        assert!(source.wait(Duration::from_secs(30)).unwrap());
        assert!(started.elapsed() < Duration::from_secs(5));
        idle_ms.set(0);
        assert!(!source.wait(Duration::from_secs(30)).unwrap());
    }

    #[test]
    fn a_source_that_cannot_answer_is_not_opened_and_a_later_failure_is_an_error() {
        assert!(Polled::new("test", THRESHOLD, || Err(BackendError::new("gone"))).is_err());
        let fail = Cell::new(false);
        let mut source = Polled::new("test", THRESHOLD, || {
            if fail.get() {
                Err(BackendError::new("gone"))
            } else {
                Ok(Duration::ZERO)
            }
        })
        .unwrap();
        fail.set(true);
        assert!(source.wait(Duration::from_millis(1)).is_err());
    }
}
