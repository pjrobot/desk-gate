//! What desk-gate reads from and does to the machine, as traits.
//!
//! The daemon's logic is written against these and knows nothing of nftables
//! or logind. Each operating system implements them once: Linux in full, and
//! Windows as far as its module says.

use std::collections::BTreeSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use crate::protocol::Refused;
use crate::ruleset::Gate;
use crate::session::DeskSession;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

/// A backend could not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendError(pub String);

impl BackendError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

impl From<std::io::Error> for BackendError {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, BackendError>;

/// The addresses and TCP ports something on this machine is listening on. It
/// needs no privileges, so a client of the daemon can ask for itself.
pub fn listeners() -> Result<Vec<SocketAddr>> {
    #[cfg(target_os = "linux")]
    return linux::listeners::listeners();
    #[cfg(windows)]
    return windows::tcp::listeners();
    #[cfg(not(any(target_os = "linux", windows)))]
    Err(BackendError::new(
        "can't tell which ports are in use on this system",
    ))
}

/// Their ports alone.
pub fn listening_ports() -> Result<BTreeSet<u16>> {
    Ok(listeners()?.iter().map(SocketAddr::port).collect())
}

/// An open TCP connection, seen from this machine. An IPv4 client of a
/// listener on both families has its IPv4 address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub local: SocketAddr,
    pub remote: SocketAddr,
    /// Whose this end is, where the system says.
    pub uid: Option<u32>,
}

/// The TCP connections open on this machine. Like the two below, it needs no
/// privileges.
pub fn open_connections() -> Result<Vec<Connection>> {
    #[cfg(target_os = "linux")]
    return linux::listeners::open_connections();
    #[cfg(windows)]
    return windows::tcp::open_connections();
    #[cfg(not(any(target_os = "linux", windows)))]
    Err(BackendError::new(
        "can't tell which connections are open on this system",
    ))
}

/// The machines this one has lately talked to directly, without its routers.
pub fn neighbours() -> Result<Vec<Ipv4Addr>> {
    #[cfg(target_os = "linux")]
    return linux::neighbours::neighbours();
    #[cfg(windows)]
    return windows::neighbours::neighbours();
    #[cfg(not(any(target_os = "linux", windows)))]
    Err(BackendError::new(
        "can't tell the neighbours on this system",
    ))
}

/// The name of `address`, if this system can find one. It may ask a name
/// server, and wait for it.
pub fn name_of(address: IpAddr) -> Option<String> {
    #[cfg(target_os = "linux")]
    return linux::neighbours::name_of(address);
    #[cfg(windows)]
    return windows::neighbours::name_of(address);
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = address;
        None
    }
}

/// The firewall half: keeps the gated clients out, or lets them in.
///
/// The rule every implementation must keep is fail-closed: the gate is open
/// only while [`hold_open`](Enforcer::hold_open) keeps being called. When the
/// calls stop, because the daemon died, hung or was killed, the gate shuts by
/// itself.
pub trait Enforcer {
    /// Puts the enforcement in place from nothing, with the clients blocked.
    /// Called at start, and again if the enforcement is found to be gone.
    fn load_blocked(&mut self) -> Result<()>;

    /// Describes another gate: other clients, ports or times. Nothing in
    /// place changes until [`load_blocked`](Enforcer::load_blocked), which is
    /// to be called next.
    fn regate(&mut self, gate: Gate) -> Result<()>;

    /// Opens the gate, or keeps it open a little longer. Called on every tick
    /// while the verdict is allow.
    fn hold_open(&mut self) -> Result<()>;

    /// Shuts the gate to new connections. Called on every tick while the
    /// verdict is block, with how much longer the clients' established
    /// connections may live; at zero they are cut. If the daemon stops
    /// calling, they are still cut when the time last given runs out.
    fn close(&mut self, drain: Duration) -> Result<()>;

    /// How many connections the gated clients have open to the gated ports.
    fn connections(&mut self) -> Result<usize>;

    /// Whom the gate has refused since it was last loaded, or in the last
    /// [`REMEMBERED`](crate::ruleset::REMEMBERED) seconds if that is less.
    fn refusals(&mut self) -> Result<Vec<Refused>> {
        Err(BackendError::new("refusals aren't counted on this system"))
    }
}

/// Shuts the gate from outside the daemon: the `close` command, which the
/// unit runs after the daemon has stopped. It cannot assume the enforcement
/// in place is this version's. After an upgrade it is the old version's,
/// after another tool flushed the firewall it is nothing at all, and an
/// update of something that is not there fails. Then the enforcement is put
/// in place afresh, blocked, which is what the daemon does in the same case,
/// and the gate is shut in that. `say` is told why.
pub fn close_or_reload<E: Enforcer + ?Sized>(
    enforcer: &mut E,
    drain: Duration,
    say: &dyn Fn(&str),
) -> Result<()> {
    let Err(first) = enforcer.close(drain) else {
        return Ok(());
    };
    say(&format!(
        "the gate could not be shut as it stands ({first}); reloading it blocked"
    ));
    enforcer.load_blocked()?;
    enforcer.close(drain)
}

/// The login sessions: is someone at the desk, is it locked, is it on screen.
pub trait SessionProbe {
    /// The session the decision is about; `None` when there is no graphical
    /// session. An error blocks.
    fn desk(&mut self) -> Result<Option<DeskSession>>;
}

/// Whether the person has stopped giving input. It runs in the agent, inside
/// the session, because that is where every desktop makes it available.
pub trait IdleSource {
    /// Waits until the idle state changes or `timeout` passes, and returns
    /// the state: true once there has been no input for the threshold the
    /// source was made with. An error means the source is gone (the
    /// compositor exited, say) and the agent should start over.
    fn wait(&mut self, timeout: Duration) -> Result<bool>;

    /// Which mechanism this is, for the log.
    fn name(&self) -> &'static str;
}

pub trait MemoryProbe {
    /// Available memory in MiB. An error blocks.
    fn available_mib(&mut self) -> Result<u64>;

    /// Installed memory in MiB, as far as the system can use it.
    fn installed_mib(&mut self) -> Result<u64>;
}

pub trait GpuFaultProbe {
    /// Epoch seconds of the most recent GPU fault seen, if any. An error
    /// means faults can't be watched for just now; the last one known still
    /// counts.
    fn last_fault(&mut self) -> Result<Option<f64>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// An enforcer whose `close` fails until the enforcement has been
    /// loaded, as nft does against a table that is not this version's.
    struct Foreign {
        loaded: bool,
        loadable: bool,
        calls: Vec<String>,
    }

    impl Enforcer for Foreign {
        fn regate(&mut self, _: Gate) -> Result<()> {
            Ok(())
        }

        fn load_blocked(&mut self) -> Result<()> {
            self.calls.push("load".to_string());
            if !self.loadable {
                return Err(BackendError::new("Operation not permitted"));
            }
            self.loaded = true;
            Ok(())
        }
        fn hold_open(&mut self) -> Result<()> {
            unreachable!("closing never opens the gate")
        }
        fn close(&mut self, drain: Duration) -> Result<()> {
            self.calls.push(format!("close {}", drain.as_secs()));
            if self.loaded {
                Ok(())
            } else {
                Err(BackendError::new("No such file or directory"))
            }
        }
        fn connections(&mut self) -> Result<usize> {
            Ok(0)
        }
    }

    fn closing(loaded: bool, loadable: bool) -> (Result<()>, Vec<String>, Vec<String>) {
        let mut enforcer = Foreign {
            loaded,
            loadable,
            calls: Vec::new(),
        };
        let said = RefCell::new(Vec::new());
        let result = close_or_reload(&mut enforcer, Duration::from_secs(120), &|line| {
            said.borrow_mut().push(line.to_string());
        });
        (result, enforcer.calls, said.into_inner())
    }

    #[test]
    fn closing_what_this_version_loaded_is_one_step_and_says_nothing() {
        let (result, calls, said) = closing(true, true);
        assert_eq!(result, Ok(()));
        assert_eq!(calls, ["close 120"]);
        assert!(said.is_empty());
    }

    // An upgrade can leave `close` facing a table whose sets have other names.
    // That must not be reported as a failed stop.
    #[test]
    fn closing_enforcement_that_is_not_this_versions_reloads_it_blocked() {
        let (result, calls, said) = closing(false, true);
        assert_eq!(result, Ok(()));
        // Loaded blocked, then closed with the drain it was asked for.
        assert_eq!(calls, ["close 120", "load", "close 120"]);
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("No such file or directory"), "{said:?}");
        assert!(said[0].contains("reloading it blocked"), "{said:?}");
    }

    #[test]
    fn a_reload_that_fails_is_the_error() {
        let (result, calls, _) = closing(false, false);
        assert_eq!(result, Err(BackendError::new("Operation not permitted")));
        assert_eq!(calls, ["close 120", "load"]);
    }
}
