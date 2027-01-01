//! The Linux [`Enforcer`]: desk-gate's own nftables table, driven by running
//! `nft -f -` with a ruleset on standard input, and netlink `SOCK_DESTROY`
//! for the connections still open when the drain time is up. `nft list` is run
//! only when someone asks who was refused.
//!
//! `nft` is run by absolute path with an empty environment. The daemon needs
//! `CAP_NET_ADMIN` and nothing else, and passes it to `nft` as an ambient
//! capability (see the systemd unit).

use std::io::Write as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::sockdiag;
use crate::clock;
use crate::platform::{BackendError, Enforcer, Result};
use crate::protocol::Refused;
use crate::ruleset::{self, Gate, REMEMBERED};

/// Where distributions put `nft`. Never looked up on `PATH`.
const NFT_PATHS: [&str; 3] = ["/usr/sbin/nft", "/usr/bin/nft", "/sbin/nft"];

pub struct NftEnforcer {
    nft: PathBuf,
    gate: Gate,
    awake: Awake,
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
        Ok(Self {
            nft,
            gate,
            awake: Awake::new(),
        })
    }

    /// Hands `ruleset` to nft. An nft that was killed by a signal is run
    /// once more: it was not refused anything, it was interrupted, and the
    /// usual cause is a stop signal sent to the daemon and its children
    /// together (systemd's default, a terminal's Ctrl-C). The update is one
    /// transaction, so an interrupted one changed nothing, and whatever the
    /// daemon does next (shutting the gate on its way out) starts from a
    /// table it knows.
    fn run(&self, ruleset: &str) -> Result<()> {
        self.nft(&["-f", "-"], ruleset).map(|_| ())
    }

    /// Runs nft with `args` and `input`, and gives what it prints.
    fn nft(&self, args: &[&str], input: &str) -> Result<String> {
        match self.run_once(args, input) {
            Err(Failure::Killed(_)) => self.run_once(args, input).map_err(Failure::into_error),
            other => other.map_err(Failure::into_error),
        }
    }

    fn run_once(&self, args: &[&str], input: &str) -> std::result::Result<String, Failure> {
        let refused = |message: String| Failure::Refused(BackendError(message));
        let mut child = Command::new(&self.nft)
            .args(args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| refused(format!("{}: {e}", self.nft.display())))?;
        if let Some(mut stdin) = child.stdin.take() {
            // A failed write shows up as nft's own error below.
            let _ = stdin.write_all(input.as_bytes());
        }
        let output = child
            .wait_with_output()
            .map_err(|e| refused(e.to_string()))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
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

/// When things happened that the kernel dates by a clock that stops while the
/// machine is suspended, as nftables' timeouts do. It is told the time on
/// every update, and remembers where the two clocks came apart.
struct Awake {
    started: Instant,
    /// The clock that stops, when it was last looked at.
    looked: u64,
    /// From this moment on that clock, the epoch is this much ahead of it.
    ahead: Vec<(u64, u64)>,
}

impl Awake {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            looked: 0,
            ahead: Vec::new(),
        }
    }

    fn look(&mut self) {
        // `Instant` is CLOCK_MONOTONIC on Linux, which stops too.
        self.note(self.started.elapsed().as_secs(), clock::now());
    }

    fn note(&mut self, awake: u64, epoch: u64) {
        let ahead = epoch.saturating_sub(awake);
        // They are read one after the other: a second apart is no change.
        if self
            .ahead
            .last()
            .is_none_or(|(_, before)| before.abs_diff(ahead) > 1)
        {
            // logind wakes the daemon right before a suspend, so what is
            // later than the last look came after it.
            self.ahead.push((self.looked, ahead));
        }
        self.looked = awake;
        // Of what is older than any refusal, the last still holds.
        let forgotten = awake.saturating_sub(REMEMBERED);
        let old = self.ahead.partition_point(|(from, _)| *from <= forgotten);
        self.ahead.drain(..old.saturating_sub(1));
    }

    /// The epoch second that was `ago` seconds before the last look.
    fn epoch(&self, ago: u64) -> u64 {
        let at = self.looked.saturating_sub(ago);
        let after = self.ahead.partition_point(|(from, _)| *from < at);
        let ahead = self.ahead.get(after.saturating_sub(1));
        at + ahead.map_or(0, |(_, ahead)| *ahead)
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
        self.awake.look();
        self.run(&self.gate.hold_open())
    }

    fn close(&mut self, drain: Duration) -> Result<()> {
        self.awake.look();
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

    fn refusals(&mut self) -> Result<Vec<Refused>> {
        // Numeric, so that a uid is not looked up and a time is in seconds.
        let listing = self.nft(&["-n", "list", "table", "inet", "desk_gate"], "")?;
        self.awake.look();
        Ok(ruleset::refused(&listing)
            .into_iter()
            .map(|count| Refused {
                client: count.client,
                port: count.port,
                times: count.times,
                last: self.awake.epoch(count.ago),
            })
            .collect())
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
            awake: Awake::new(),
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
    fn the_refusals_are_asked_of_nft_in_numbers_and_dated() {
        let dir = RunDir::new();
        let mut nft = enforcer(
            &dir,
            "echo 'set refused4 { elements = { 192.0.2.10 . 11434 counter packets 3 bytes 180 expires 86400s } }'",
        );
        let before = clock::now();
        let refused = nft.refusals().unwrap();
        assert_eq!(calls(&dir)[0], "-n list table inet desk_gate");
        assert_eq!(refused.len(), 1);
        assert_eq!((refused[0].port, refused[0].times), (11434, 3));
        assert!(refused[0].last.abs_diff(before) <= 2, "{refused:?}");
    }

    /// Refused before and after an hour's suspend, which the timeouts in the
    /// table know nothing of.
    #[test]
    fn a_suspend_does_not_move_a_refusal() {
        let mut awake = Awake::new();
        awake.note(0, 10_000);
        awake.note(100, 10_100);
        awake.note(101, 10_101 + 3600);
        awake.note(200, 10_200 + 3600);
        assert_eq!(awake.epoch(150), 10_050);
        assert_eq!(awake.epoch(99), 10_101 + 3600);
        assert_eq!(awake.epoch(20), 10_180 + 3600);
        // A second's difference between the two readings is not a suspend.
        awake.note(300, 10_301 + 3600);
        assert_eq!(awake.ahead.len(), 2);
        // What no refusal can be as old as any more is dropped.
        awake.note(REMEMBERED + 200, 10_200 + 3600 + REMEMBERED);
        assert_eq!(awake.ahead.len(), 1);
        assert_eq!(awake.epoch(0), 10_200 + 3600 + REMEMBERED);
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
