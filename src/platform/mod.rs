//! What desk-gate reads from and does to the machine, as traits.
//!
//! The daemon's logic is written against these and knows nothing of nftables
//! or logind. Each operating system implements them once; Linux is the only
//! one so far.

use std::fmt;
use std::time::Duration;

use crate::session::DeskSession;

#[cfg(target_os = "linux")]
pub mod linux;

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
}

pub trait GpuFaultProbe {
    /// Epoch seconds of the most recent GPU fault seen, if any. An error
    /// means faults can't be watched for just now; the last one known still
    /// counts.
    fn last_fault(&mut self) -> Result<Option<f64>>;
}
