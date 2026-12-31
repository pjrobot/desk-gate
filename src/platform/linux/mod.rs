//! The Linux backends: nftables, logind, `/proc/meminfo`, the kernel log,
//! and in the agent the desktop's idle notification.

pub mod idle;
pub mod journal;
pub mod listeners;
pub mod logind;
pub mod neighbours;
pub mod nft;
pub mod notify;
pub mod sockdiag;

use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use crate::memory;
use crate::platform::{BackendError, MemoryProbe, Result};

/// Memory from `/proc/meminfo`.
pub struct ProcMeminfo {
    path: PathBuf,
}

impl ProcMeminfo {
    pub fn new() -> Self {
        // DESK_GATE_MEMINFO is for tests only.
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

    fn installed_mib(&mut self) -> Result<u64> {
        let text = std::fs::read_to_string(&self.path)?;
        memory::installed_mib(&text)
            .ok_or_else(|| BackendError::new(format!("no MemTotal in {}", self.path.display())))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::tests::RunDir;
    // error the decision blocks on.
    #[test]
    fn meminfo_that_is_missing_or_lacks_the_line_is_an_error() {
        let dir = RunDir::new();
        let path = dir.0.join("meminfo");
        let mut probe = ProcMeminfo { path: path.clone() };
        assert!(probe.available_mib().is_err());
        assert!(probe.installed_mib().is_err());
        std::fs::write(&path, "MemTotal:       49000000 kB\n").unwrap();
        let error = probe.available_mib().unwrap_err();
        assert!(error.0.starts_with("no MemAvailable in "), "{error}");
        assert_eq!(probe.installed_mib(), Ok(47_851));
        std::fs::write(&path, "MemAvailable:   10485760 kB\n").unwrap();
        assert_eq!(probe.available_mib(), Ok(10_240));
        let error = probe.installed_mib().unwrap_err();
        assert!(error.0.starts_with("no MemTotal in "), "{error}");
    }
}
