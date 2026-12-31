//! desk-gate: keep automated clients (a CI runner, a batch pipeline) off a
//! machine's GPU services while someone is using the desktop.
//!
//! The crate is in two layers:
//!
//! - **The logic**, which compiles and is tested on any target: the decision
//!   ([`decide`]), the daemon's tick around it ([`daemon`]), who may ask the
//!   daemon for what ([`control`]), and the formats that are interfaces
//!   ([`state`], [`protocol`], [`config`]).
//! - **The backends** ([`platform`]): what is read from and done to the
//!   machine, behind traits, one implementation per operating system.

pub mod agent;
pub mod check;
pub mod clients;
pub mod clock;
pub mod config;
pub mod control;
pub mod daemon;
pub mod decide;
pub mod duration;
pub mod gpu;
pub mod memory;
pub mod platform;
pub mod protocol;
pub mod ruleset;
pub mod services;
pub mod session;
pub mod settings;
pub mod state;

// The program itself: the socket (a named pipe on Windows), the threads and
// the commands, where there is a backend for the operating system.
#[cfg(any(target_os = "linux", windows))]
pub mod cli;
#[cfg(any(target_os = "linux", windows))]
pub mod server;

/// Says that a test could not run here, where the test harness does not hide
/// it: a skipped test otherwise looks the same as a passed one.
#[cfg(test)]
pub(crate) fn skipped(test: &str, why: &str) {
    use std::io::Write as _;
    let line = format!("SKIPPED {test}: {why}\n");
    match std::fs::OpenOptions::new().write(true).open("/dev/stderr") {
        Ok(mut stderr) => {
            let _ = stderr.write_all(line.as_bytes());
        }
        Err(_) => eprint!("{line}"),
    }
}

/// What `desk-gate --version` prints after the name.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
