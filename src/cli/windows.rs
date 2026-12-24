//! What the `desk-gate` program does on Windows so far.
//!
//! The commands that talk to the daemon (`status`, `allow`, `block`, `auto`)
//! are the shared ones, over the named pipe. `agent` and `probe` are here.
//! Nothing starts the daemon yet: it is to run as a Windows service, and
//! until it does, `daemon`, `load` and `close` say so and change nothing.

use std::process::ExitCode;
use std::time::Duration;

use super::{CommandHelp, config_path, fail, misuse};
use crate::config::Config;
use crate::platform::windows::idle::LastInput;
use crate::platform::windows::sessions::{self, WtsSessions};
use crate::platform::windows::{GlobalMemory, identity};
use crate::platform::{IdleSource, MemoryProbe, Result, SessionProbe};

fn not_yet(what: &str) -> ExitCode {
    fail(format!(
        "{what} is not available on Windows yet: the daemon is to run as a Windows service, which this version does not have"
    ))
}

pub(super) fn daemon() -> ExitCode {
    not_yet("the daemon")
}

/// Loading the filters by hand would leave them in place for good, with
/// nothing here yet to take them out again.
pub(super) fn load() -> ExitCode {
    not_yet("`load`")
}

pub(super) fn close() -> ExitCode {
    not_yet("`close`")
}

pub(super) fn migrate_config(_: &CommandHelp, _: &[String]) -> ExitCode {
    fail("there is nothing to migrate on Windows: desk-gate 0.1 ran on Linux only")
}

/// The idle source for this session.
pub(super) fn open_idle(threshold: Duration) -> Result<Box<dyn IdleSource>> {
    Ok(Box::new(LastInput::open(threshold)?))
}

/// Shows what the backends read on this machine, changing nothing.
pub(super) fn probe(command: &CommandHelp, idle_seconds: Option<&String>) -> ExitCode {
    let idle_seconds = match idle_seconds.map(|text| text.parse::<u64>().map_err(|_| text)) {
        Some(Err(text)) => {
            return misuse(
                command,
                format!("'{text}' is not a whole number of seconds"),
            );
        }
        Some(Ok(seconds)) => Some(seconds),
        None => None,
    };
    match Config::load(&config_path()) {
        Ok(config) => {
            println!(
                "config: {} (clients: {})",
                config_path().display(),
                config.clients()
            );
            let (_, missing) = identity::resolve(&config.users);
            println!("users not found: {missing:?} (local users are not gated on Windows yet)");
        }
        Err(e) => println!("config: {e}"),
    }
    match identity::own() {
        Ok(identity::ADMINISTRATOR) => println!("running as: an administrator (elevated)"),
        Ok(_) => println!("running as: an ordinary user (not elevated)"),
        Err(e) => println!("running as: unknown ({e})"),
    }
    match GlobalMemory.available_mib() {
        Ok(mib) => println!("memory: {mib} MiB available"),
        Err(e) => println!("memory: unreadable ({e})"),
    }
    match sessions::sessions() {
        Ok(sessions) => {
            for s in &sessions {
                println!(
                    "session {}: user {} active {} console {} locked {}",
                    s.id,
                    s.user.as_deref().unwrap_or("(none)"),
                    s.active,
                    s.console,
                    s.locked
                );
            }
            match WtsSessions.desk() {
                Ok(Some(desk)) => println!(
                    "desk: session {} (locked {}, foreground {})",
                    desk.id, desk.locked, desk.foreground
                ),
                Ok(None) => println!("desk: nobody is logged in"),
                Err(e) => println!("desk: unreadable ({e})"),
            }
        }
        Err(e) => println!("sessions: unreadable ({e})"),
    }
    println!("GPU faults: not watched for on Windows");
    let Some(seconds) = idle_seconds else {
        println!("idle: not tried (give a number of seconds, in your own session, to try it)");
        return ExitCode::SUCCESS;
    };
    let threshold = Duration::from_secs(seconds.max(1));
    match open_idle(threshold) {
        Ok(mut source) => {
            println!(
                "idle: {} opened; watching for {}s with a {}s threshold",
                source.name(),
                seconds * 3,
                seconds
            );
            let until = std::time::Instant::now() + threshold * 3;
            loop {
                let left = until.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    break;
                }
                match source.wait(left) {
                    Ok(idle) => println!("idle: {}", if idle { "idle" } else { "in use" }),
                    Err(e) => {
                        println!("idle: the source failed ({e})");
                        break;
                    }
                }
            }
        }
        Err(e) => println!("idle: {e}"),
    }
    ExitCode::SUCCESS
}
