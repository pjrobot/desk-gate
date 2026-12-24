//! The Linux [`GpuFaultProbe`]: amdgpu faults in the kernel log, read through
//! `journalctl -k` as the bash version did.
//!
//! One `journalctl -k -f` follows the log for as long as the daemon runs, and
//! one bounded look back at start recovers a fault from before a restart.
//! The daemon's user needs to be allowed to read the system journal (the
//! unit adds the `systemd-journal` group); `/dev/kmsg` would need
//! `CAP_SYSLOG` on most distributions, which is more than this is worth.

use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::clock;
use crate::gpu;
use crate::platform::{BackendError, GpuFaultProbe, Result};

/// Never looked up on `PATH`.
const JOURNALCTL_PATHS: [&str; 2] = ["/usr/bin/journalctl", "/bin/journalctl"];

pub struct KernelLog {
    journalctl: Option<PathBuf>,
    cooldown_seconds: u64,
    newest: Arc<Mutex<Option<f64>>>,
    /// Called when the follower sees a fault, so the daemon acts at once.
    on_fault: Arc<dyn Fn() + Send + Sync>,
    follower: Option<Child>,
    looked_back: bool,
}

impl KernelLog {
    pub fn new(cooldown_seconds: u64, on_fault: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::with_program(
            JOURNALCTL_PATHS
                .iter()
                .map(PathBuf::from)
                .find(|path| path.is_file()),
            cooldown_seconds,
            on_fault,
        )
    }

    /// As [`new`](Self::new), reading the log through `journalctl`: the
    /// tests' way in, with a program that stands in for it.
    fn with_program(
        journalctl: Option<PathBuf>,
        cooldown_seconds: u64,
        on_fault: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let mut log = Self {
            journalctl,
            cooldown_seconds,
            newest: Arc::new(Mutex::new(None)),
            on_fault,
            follower: None,
            looked_back: false,
        };
        // The live stream starts before the look back, so no event falls
        // between them.
        let _ = log.follow();
        log
    }

    fn journalctl(&self) -> Result<Command> {
        let path = self
            .journalctl
            .as_ref()
            .ok_or_else(|| BackendError::new("journalctl not found"))?;
        let mut command = Command::new(path);
        command.env_clear().stdin(Stdio::null());
        unprivileged(&mut command);
        Ok(command)
    }

    fn follow(&mut self) -> Result<()> {
        let mut child = self
            .journalctl()?
            .args(["-k", "-f", "-n", "0", "-o", "short-unix"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(stdout) = child.stdout.take() {
            let newest = Arc::clone(&self.newest);
            let on_fault = Arc::clone(&self.on_fault);
            std::thread::Builder::new()
                .name("kernel-log".to_string())
                .spawn(move || {
                    for line in BufReader::new(stdout).lines() {
                        let Ok(line) = line else { break };
                        if let Some(at) = gpu::fault_time(&line) {
                            note(&newest, Some(at));
                            on_fault();
                        }
                    }
                })?;
        }
        self.follower = Some(child);
        Ok(())
    }

    fn look_back(&mut self) -> Result<()> {
        let since = clock::now().saturating_sub(self.cooldown_seconds);
        let output = self
            .journalctl()?
            .args(["-k", "-o", "short-unix", "--since", &format!("@{since}")])
            .output()?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            let first = stderr.lines().next().unwrap_or("no error message");
            return Err(BackendError(format!(
                "journalctl: {first} ({})",
                output.status
            )));
        }
        // Without access journalctl succeeds and shows only the caller's own
        // entries, which never include the kernel's: say so, don't go blind.
        if stderr.contains("not seeing messages from other users") {
            return Err(BackendError::new(
                "not allowed to read the system journal (is the daemon's user in the systemd-journal group?)",
            ));
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            note(&self.newest, gpu::fault_time(line));
        }
        Ok(())
    }
}

fn note(newest: &Mutex<Option<f64>>, seen: Option<f64>) {
    let mut newest = newest
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *newest = gpu::newest(*newest, seen);
}

/// `journalctl` only reads: it is started without the daemon's ambient
/// capability, and told to exit if the daemon dies.
#[allow(unsafe_code)]
fn unprivileged(command: &mut Command) {
    // SAFETY: the closure runs in the child between fork and exec. It makes
    // two prctl system calls through rustix, which allocate nothing, take no
    // locks and touch no state shared with the parent.
    unsafe {
        command.pre_exec(|| {
            rustix::thread::clear_ambient_capability_set()?;
            rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM))?;
            Ok(())
        });
    }
}

impl GpuFaultProbe for KernelLog {
    fn last_fault(&mut self) -> Result<Option<f64>> {
        if !self.looked_back {
            self.look_back()?;
            self.looked_back = true;
        }
        let following = match &mut self.follower {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        };
        if !following {
            // Start it again for next time, and report this one as an outage.
            self.follower = None;
            self.follow()?;
            return Err(BackendError::new("journalctl -k -f had stopped; restarted"));
        }
        Ok(*self
            .newest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()))
    }
}

impl Drop for KernelLog {
    fn drop(&mut self) {
        if let Some(mut child) = self.follower.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    //! The reader against a program that stands in for `journalctl`: the
    //! cases of the bash version's `test/gpu-reset.bats`, which ran its
    //! watcher against the same three behaviours.
    //!
    //! The stand-in is a shell script written per test. The reader starts it
    //! with an empty environment, so everything it needs is in its text.

    use super::*;
    use crate::control::tests::{RunDir, write_script};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn stand_in(dir: &RunDir, body: &str) -> Option<PathBuf> {
        let path = dir.0.join("journalctl");
        write_script(
            &path,
            &format!(
                "#!/bin/sh\nsleep=/usr/bin/sleep\n[ -x $sleep ] || sleep=/bin/sleep\nfollow=0\ncase \" $* \" in *\" -f \"*) follow=1 ;; esac\n{body}\n"
            ),
        );
        Some(path)
    }

    fn counted() -> (Arc<AtomicUsize>, Arc<dyn Fn() + Send + Sync>) {
        let count = Arc::new(AtomicUsize::new(0));
        let on_fault = {
            let count = Arc::clone(&count);
            Arc::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            })
        };
        (count, on_fault)
    }

    /// Asks until `wanted` is the answer, for a few seconds.
    fn eventually(log: &mut KernelLog, wanted: &Result<Option<f64>>) -> Result<Option<f64>> {
        let started = Instant::now();
        loop {
            let answer = log.last_fault();
            if answer == *wanted || started.elapsed() > Duration::from_secs(10) {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // gpu-reset.bats: "a burst of reset events makes one block, and status
    // explains it": the newest amdgpu event of the burst is the one kept.
    #[test]
    fn a_burst_in_the_live_log_leaves_its_newest_amdgpu_event() {
        let dir = RunDir::new();
        let now = clock::now();
        let program = stand_in(
            &dir,
            &format!(
                "if [ $follow = 1 ]; then
    echo '{a}.000000 kernel: amdgpu ring gfx timeout'
    echo '{b}.000000 kernel: amdgpu MES failed'
    echo '{c}.000000 kernel: amdgpu GPU reset begin'
    echo '{now}.000000 kernel: amdgpu ring gfx timeout'
    echo '{now}.000001 kernel: nouveau ring gfx timeout'
    echo '{later}.000000 kernel: amdgpu: resumed'
    exec $sleep 60
fi
echo '{old}.000000 kernel: amdgpu ring gfx timeout'",
                a = now - 3,
                b = now - 2,
                c = now - 1,
                later = now + 5,
                old = now - 5,
            ),
        );
        let (faults, on_fault) = counted();
        let mut log = KernelLog::with_program(program, 1800, on_fault);
        assert_eq!(
            eventually(&mut log, &Ok(Some(now as f64))),
            Ok(Some(now as f64))
        );
        // The daemon was woken for each of the four amdgpu faults, and not
        // for another driver's line or for an amdgpu line that is no fault.
        let started = Instant::now();
        while faults.load(Ordering::SeqCst) < 4 && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(faults.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn a_fault_from_before_the_daemon_started_is_found_by_looking_back() {
        let dir = RunDir::new();
        let now = clock::now();
        let args = dir.0.join("args");
        let program = stand_in(
            &dir,
            &format!(
                "if [ $follow = 1 ]; then exec $sleep 60; fi
echo \"$*\" >'{}'
echo '{}.500000 kernel: amdgpu 0000:03:00.0: amdgpu: GPU reset begin!'",
                args.display(),
                now - 600,
            ),
        );
        let (faults, on_fault) = counted();
        let mut log = KernelLog::with_program(program, 1800, on_fault);
        assert_eq!(log.last_fault(), Ok(Some((now - 600) as f64 + 0.5)));
        // Bounded by the cooldown: an older fault could not matter.
        let asked = std::fs::read_to_string(args).unwrap();
        let since: u64 = asked
            .trim_end()
            .strip_prefix("-k -o short-unix --since @")
            .expect(&asked)
            .parse()
            .unwrap();
        assert!((now - 1801..=now - 1799).contains(&since), "{asked}");
        // Found, not seen happening: nothing to wake for.
        assert_eq!(faults.load(Ordering::SeqCst), 0);
    }

    // gpu-reset.bats: "without journald it warns once and honours the
    // override": every read is an error, which the daemon turns into one
    // warning (src/daemon.rs).
    #[test]
    fn a_journalctl_that_fails_is_an_error_every_time() {
        let dir = RunDir::new();
        let (_, on_fault) = counted();
        let mut log = KernelLog::with_program(
            stand_in(&dir, "echo 'no journal' >&2\nexit 1"),
            60,
            on_fault,
        );
        for _ in 0..3 {
            let error = log.last_fault().unwrap_err();
            assert!(error.0.starts_with("journalctl: no journal"), "{error}");
        }
        let (_, on_fault) = counted();
        let mut absent = KernelLog::with_program(None, 60, on_fault);
        assert_eq!(
            absent.last_fault(),
            Err(BackendError::new("journalctl not found"))
        );
    }

    #[test]
    fn a_journal_the_daemon_may_not_read_is_an_error_not_an_empty_log() {
        let dir = RunDir::new();
        let (_, on_fault) = counted();
        let mut log = KernelLog::with_program(
            stand_in(
                &dir,
                "if [ $follow = 1 ]; then exec $sleep 60; fi
echo 'Hint: You are currently not seeing messages from other users and the system.' >&2",
            ),
            60,
            on_fault,
        );
        let error = log.last_fault().unwrap_err();
        assert!(error.0.contains("systemd-journal group"), "{error}");
    }

    // gpu-reset.bats: "each separate journal outage warns again": a follower
    // that dies is reported once and started again, each time it dies.
    #[test]
    fn a_follower_that_dies_is_an_outage_and_is_started_again() {
        let dir = RunDir::new();
        let starts = dir.0.join("starts");
        let stay = dir.0.join("stay");
        let up = dir.0.join("up");
        // The follower exits at once until the test says to stay up, and
        // says so when it does.
        let program = stand_in(
            &dir,
            &format!(
                "[ $follow = 1 ] || exit 0
echo started >>'{}'
[ -e '{}' ] || exit 1
echo up >'{}'
exec $sleep 60",
                starts.display(),
                stay.display(),
                up.display(),
            ),
        );
        let started = || {
            std::fs::read_to_string(&starts)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let (_, on_fault) = counted();
        let mut log = KernelLog::with_program(program, 60, on_fault);
        let outage = Err(BackendError::new("journalctl -k -f had stopped; restarted"));
        // The first follower dies: one outage, and a second is started,
        // which dies too: another.
        assert_eq!(eventually(&mut log, &outage), outage);
        assert_eq!(eventually(&mut log, &outage), outage);
        assert!(started() >= 2);
        // Once it stays up, the outage is over.
        std::fs::write(&stay, "").unwrap();
        assert_eq!(eventually(&mut log, &Ok(None)), Ok(None));
        // A follower counts as alive from the moment it is spawned, which is
        // before it has written its line or looked for `stay`: that look may
        // have seen one that is about to die. Keep looking until one says it
        // is up, or the count below can still move under the test.
        let waiting = Instant::now();
        while !up.exists() && waiting.elapsed() < Duration::from_secs(10) {
            let _ = log.last_fault();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(up.exists(), "no follower stayed up");
        let before = started();
        assert_eq!(log.last_fault(), Ok(None));
        assert_eq!(started(), before);
    }
}
