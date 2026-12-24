//! The Linux backends: nftables, logind, `/proc/meminfo`, the kernel log,
//! and in the agent the desktop's idle notification.

pub mod idle;
pub mod journal;
pub mod logind;
pub mod nft;
pub mod sockdiag;

use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use crate::memory;
use crate::platform::{BackendError, MemoryProbe, Result};

/// Available memory from `/proc/meminfo`.
pub struct ProcMeminfo {
    path: PathBuf,
}

impl ProcMeminfo {
    pub fn new() -> Self {
        // DESK_GATE_MEMINFO is for tests only, as in the bash version.
        let path = std::env::var_os("DESK_GATE_MEMINFO")
            .map_or_else(|| PathBuf::from("/proc/meminfo"), PathBuf::from);
        Self { path }
    }
}

impl Default for ProcMeminfo {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryProbe for ProcMeminfo {
    fn available_mib(&mut self) -> Result<u64> {
        let text = std::fs::read_to_string(&self.path)?;
        memory::available_mib(&text)
            .ok_or_else(|| BackendError::new(format!("no MemAvailable in {}", self.path.display())))
    }
}

/// The uid at the other end of `stream`, from the kernel (`SO_PEERCRED`): it
/// is the uid the peer had when it connected, and the peer can't forge it.
pub fn peer_uid(stream: &UnixStream) -> std::io::Result<u32> {
    Ok(rustix::net::sockopt::socket_peercred(stream)?.uid.as_raw())
}

/// The uid this process runs as.
pub fn own_uid() -> u32 {
    rustix::process::getuid().as_raw()
}
