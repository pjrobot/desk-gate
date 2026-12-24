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
        let mut log = Self {
            journalctl: JOURNALCTL_PATHS
                .iter()
                .map(PathBuf::from)
                .find(|path| path.is_file()),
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
