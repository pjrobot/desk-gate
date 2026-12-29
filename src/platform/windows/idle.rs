//! The [`IdleSource`] for Windows: `GetLastInputInfo`, which says when this
//! session last had keyboard or pointer input. It answers for the session of
//! the process that asks, which is why the agent runs inside the person's
//! session and the daemon cannot ask for them.

use std::time::{Duration, Instant};

use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

use crate::platform::{BackendError, IdleSource, Result};

/// How often the last-input time is looked at. Windows has no notification
/// for it, and a look costs next to nothing.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The time between two readings of the system's millisecond tick counter,
/// which wraps round every 49.7 days.
fn since(now: u32, then: u32) -> Duration {
    Duration::from_millis(u64::from(now.wrapping_sub(then)))
}

/// How long this session has gone without input.
#[allow(unsafe_code)]
pub fn idle_for() -> Result<Duration> {
    let mut last = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `last` is a live LASTINPUTINFO with its size set, as the
    // function requires; GetTickCount takes nothing.
    let now = unsafe {
        if GetLastInputInfo(&mut last) == 0 {
            return Err(BackendError::new(format!(
                "can't read the time of the last input: {}",
                std::io::Error::last_os_error()
            )));
        }
        GetTickCount()
    };
    Ok(since(now, last.dwTime))
}

/// Idle once there has been no input for `threshold`.
pub struct LastInput {
    threshold: Duration,
    idle: bool,
}

impl LastInput {
    /// Fails where there is no input to ask about (a service's session).
    pub fn open(threshold: Duration) -> Result<Self> {
        idle_for()?;
        Ok(Self {
            threshold,
            idle: false,
        })
    }
}

impl IdleSource for LastInput {
    fn wait(&mut self, timeout: Duration) -> Result<bool> {
        let until = Instant::now() + timeout;
        loop {
            let idle = idle_for()? >= self.threshold;
            if idle != self.idle {
                self.idle = idle;
                return Ok(idle);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(self.idle);
            }
            std::thread::sleep(left.min(LOOK_EVERY));
        }
    }

    fn name(&self) -> &'static str {
        "GetLastInputInfo"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tick_counter_wrapping_round_does_not_read_as_weeks_of_idle() {
        assert_eq!(since(5_000, 2_000), Duration::from_secs(3));
        assert_eq!(since(1_000, u32::MAX - 999), Duration::from_secs(2));
        assert_eq!(since(7, 7), Duration::ZERO);
    }

    #[test]
    fn the_last_input_time_is_read_or_refused_but_never_made_up() {
        // In a person's session this is a duration; in a service's session
        // (a CI runner) the system may refuse. Both are honest answers.
        match idle_for() {
            Ok(idle) => eprintln!("NOTE no input here for {idle:?}"),
            Err(e) => eprintln!("NOTE {e}"),
        }
    }
}
