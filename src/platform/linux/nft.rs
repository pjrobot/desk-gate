//! The Linux [`Enforcer`]: desk-gate's own nftables table, driven by running
//! `nft -f -` with a ruleset on standard input, and netlink `SOCK_DESTROY`
//! for the connections still open when the drain time is up.
//!
//! `nft` is run by absolute path with an empty environment. The daemon needs
//! `CAP_NET_ADMIN` and nothing else, and passes it to `nft` as an ambient
//! capability (see the systemd unit).

use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::sockdiag;
use crate::platform::{BackendError, Enforcer, Result};
use crate::ruleset::Gate;

/// Where distributions put `nft`. Never looked up on `PATH`.
const NFT_PATHS: [&str; 3] = ["/usr/sbin/nft", "/usr/bin/nft", "/sbin/nft"];

pub struct NftEnforcer {
    nft: PathBuf,
    gate: Gate,
}

impl NftEnforcer {
    pub fn new(gate: Gate) -> Result<Self> {
        let nft = NFT_PATHS
            .iter()
            .map(PathBuf::from)
            .find(|path| path.is_file())
            .ok_or_else(|| {
                BackendError::new(format!(
                    "nft not found (looked in {})",
                    NFT_PATHS.join(", ")
                ))
            })?;
        Ok(Self { nft, gate })
    }

    fn run(&self, ruleset: &str) -> Result<()> {
        let mut child = Command::new(&self.nft)
            .args(["-f", "-"])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| BackendError(format!("{}: {e}", self.nft.display())))?;
        if let Some(mut stdin) = child.stdin.take() {
            // A failed write shows up as nft's own error below.
            let _ = stdin.write_all(ruleset.as_bytes());
        }
        let output = child.wait_with_output()?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first = stderr.lines().next().unwrap_or("no error message").trim();
        Err(BackendError(format!("nft: {first} ({})", output.status)))
    }
}

impl Enforcer for NftEnforcer {
    fn load_blocked(&mut self) -> Result<()> {
        self.run(&self.gate.load())
    }

    fn hold_open(&mut self) -> Result<()> {
        self.run(&self.gate.hold_open())
    }

    fn close(&mut self, drain: Duration) -> Result<()> {
        // Round up: a fraction of a second left is not "none left".
        let left = drain.as_secs() + u64::from(drain.subsec_nanos() > 0);
        self.run(&self.gate.close(left))?;
        if left == 0 {
            // The rules now reset these connections packet by packet, which
            // only tells an end that sends something. Destroying the sockets
            // tells both ends at once, so a server stops generating for a
            // client that is gone.
            sockdiag::destroy(&self.gate)?;
        }
        Ok(())
    }

    fn connections(&mut self) -> Result<usize> {
        Ok(sockdiag::gated(&self.gate)?.len())
    }
}
