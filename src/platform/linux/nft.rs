//! The Linux [`Enforcer`]: desk-gate's own nftables table, driven by running
//! `nft -f -` with a ruleset on standard input, and netlink `SOCK_DESTROY`
//! for the connections still open when the drain time is up.
//!
//! `nft` is run by absolute path with an empty environment. The daemon needs
//! `CAP_NET_ADMIN` and nothing else, and passes it to `nft` as an ambient
//! capability (see the systemd unit).

use std::io::Write as _;
use std::os::unix::process::ExitStatusExt as _;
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

    /// Hands `ruleset` to nft. An nft that was killed by a signal is run
    /// once more: it was not refused anything, it was interrupted, and the
    /// usual cause is a stop signal sent to the daemon and its children
    /// together (systemd's default, a terminal's Ctrl-C). The update is one
    /// transaction, so an interrupted one changed nothing, and whatever the
    /// daemon does next (shutting the gate on its way out) starts from a
    /// table it knows.
    fn run(&self, ruleset: &str) -> Result<()> {
        match self.run_once(ruleset) {
            Err(Failure::Killed(_)) => self.run_once(ruleset).map_err(Failure::into_error),
            other => other.map_err(Failure::into_error),
        }
    }

    fn run_once(&self, ruleset: &str) -> std::result::Result<(), Failure> {
        let refused = |message: String| Failure::Refused(BackendError(message));
        let mut child = Command::new(&self.nft)
            .args(["-f", "-"])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| refused(format!("{}: {e}", self.nft.display())))?;
        if let Some(mut stdin) = child.stdin.take() {
            // A failed write shows up as nft's own error below.
            let _ = stdin.write_all(ruleset.as_bytes());
        }
        let output = child
            .wait_with_output()
            .map_err(|e| refused(e.to_string()))?;
        if output.status.success() {
            return Ok(());
        }
        if let Some(signal) = output.status.signal() {
            return Err(Failure::Killed(BackendError(format!(
                "nft: killed by signal {signal}, twice in a row"
            ))));
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first = stderr.lines().next().unwrap_or("no error message").trim();
        Err(refused(format!("nft: {first} ({})", output.status)))
    }
}

/// Why an nft run did not succeed.
enum Failure {
    /// nft said no, or could not be run.
    Refused(BackendError),
    /// nft was killed before it finished.
    Killed(BackendError),
}

impl Failure {
    fn into_error(self) -> BackendError {
        match self {
            Self::Refused(error) | Self::Killed(error) => error,
        }
    }
}

impl Enforcer for NftEnforcer {
    fn load_blocked(&mut self) -> Result<()> {
        self.run(&self.gate.load())
    }

    fn regate(&mut self, gate: Gate) -> Result<()> {
        self.gate = gate;
        Ok(())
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

#[cfg(test)]
mod tests {
    //! How nft is run, against a script that stands in for it. What the real
    //! nft does with the rules is the namespace suite's business.

    use super::*;
    use crate::control::tests::{RunDir, write_script};

    fn enforcer(dir: &RunDir, body: &str) -> NftEnforcer {
        let nft = dir.0.join("nft");
        // Each run appends its arguments, then does what the test says. The
        // script is started with an empty environment.
        write_script(
            &nft,
            &format!(
                "#!/bin/sh\necho \"$*\" >>'{calls}'\nread -r first\necho \"$first\" >>'{calls}'\n{body}\n",
                calls = dir.0.join("calls").display()
            ),
        );
        NftEnforcer {
            nft,
            gate: Gate {
                ports: vec![11434],
                v4: Vec::new(),
                v6: Vec::new(),
                uids: Vec::new(),
                open_ttl: 60,
                drain_seconds: 120,
            },
        }
    }

    fn calls(dir: &RunDir) -> Vec<String> {
        std::fs::read_to_string(dir.0.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn an_update_is_one_run_of_nft_reading_the_batch() {
        let dir = RunDir::new();
        let mut nft = enforcer(&dir, "exit 0");
        assert_eq!(nft.hold_open(), Ok(()));
        assert_eq!(calls(&dir), ["-f -", "flush set inet desk_gate open"]);
    }

    #[test]
    fn what_nft_refuses_is_an_error_with_its_first_line_and_is_not_tried_again() {
        let dir = RunDir::new();
        let mut nft = enforcer(
            &dir,
            "echo 'Error: No such file or directory' >&2\necho 'more' >&2\nexit 1",
        );
        let error = nft.hold_open().unwrap_err();
        assert_eq!(
            error.0,
            "nft: Error: No such file or directory (exit status: 1)"
        );
        assert_eq!(calls(&dir).len(), 2, "run once: {:?}", calls(&dir));
    }

    /// A stop signal that reaches the daemon's children must not turn into a
    /// failed update: the interrupted run is repeated, and succeeds.
    #[test]
    fn an_nft_killed_by_a_signal_is_run_again() {
        let dir = RunDir::new();
        let marker = dir.0.join("killed-once");
        let mut nft = enforcer(
            &dir,
            &format!(
                "if [ ! -e '{m}' ]; then : >'{m}'; kill -TERM $$; fi\nexit 0",
                m = marker.display()
            ),
        );
        assert_eq!(nft.close(Duration::from_secs(30)), Ok(()));
        // Two runs, each given the whole batch.
        assert_eq!(
            calls(&dir),
            [
                "-f -",
                "flush set inet desk_gate open",
                "-f -",
                "flush set inet desk_gate open"
            ]
        );
    }

    #[test]
    fn an_nft_killed_every_time_is_an_error_after_two_runs() {
        let dir = RunDir::new();
        let mut nft = enforcer(&dir, "kill -KILL $$");
        let error = nft.load_blocked().unwrap_err();
        assert_eq!(error.0, "nft: killed by signal 9, twice in a row");
        assert_eq!(calls(&dir).len(), 4);
    }
}
