//! What the daemon is told over its socket, and who may tell it.
//!
//! [`Control`] is the state the socket's threads and the decision loop share:
//! the override, the agents' idle reports, and the last verdict for `status`.
//! [`Control::handle`] answers one request from one peer. The peer's uid
//! comes from the socket (`SO_PEERCRED`), never from the request:
//!
//! - anyone may ask for the status;
//! - an idle report counts only from the user whose session is at the desk;
//! - an override is taken only from that user or root;
//! - a gated user may do neither, even if it is one of those.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::decide::{Mode, Override};
use crate::protocol::{Request, Response, Status};

/// An idle report counts for this long after it was last repeated. The agent
/// repeats it every [`IDLE_REPEAT`], from the same loop that watches for
/// input, so an agent that hangs stops vouching for an idle desk.
pub const IDLE_REPORT_TTL: Duration = Duration::from_secs(45);
pub const IDLE_REPEAT: Duration = Duration::from_secs(15);

/// How long `allow`, `block` and `auto` wait for the daemon to act on them
/// before answering with the verdict as it stands.
const ACT_WAIT: Duration = Duration::from_secs(3);

/// The refusals, as the daemon words them. The CLI adds what to do next.
pub const NOT_THE_DESK: &str = "only the user at the desk, or root, may override the gate";
pub const GATED: &str = "a gated user may not override the gate";
pub const NO_STATE: &str = "no state yet";

/// Who sent a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    pub uid: u32,
    /// Which connection, so its reports can be dropped when it closes.
    pub connection: u64,
}

struct IdleReport {
    idle: bool,
    at: Instant,
    connection: u64,
}

#[derive(Default)]
struct Inner {
    override_: Option<Override>,
    /// The user whose session the last tick looked at.
    desk_uid: Option<u32>,
    idle: HashMap<u32, IdleReport>,
    status: Option<Status>,
    /// Counts requests that changed something; `served` is the count the last
    /// finished tick had seen. A request is acted on once `served` reaches
    /// the count it left.
    asked: u64,
    served: u64,
}

pub struct Control {
    inner: Mutex<Inner>,
    ticked: Condvar,
    /// Where the override is kept (`<run>/override`), so it survives a
    /// restart of the daemon but not a reboot.
    run: PathBuf,
    idle_seconds: u64,
    gated_uids: Vec<u32>,
}

/// What a tick takes from the shared state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickView {
    pub override_: Option<Override>,
    /// The desk's own agent currently reports it idle.
    pub idle: bool,
    seq: u64,
}

impl Control {
    pub fn new(run: PathBuf, idle_seconds: u64, gated_uids: Vec<u32>) -> Self {
        let override_ = std::fs::read_to_string(run.join("override"))
            .ok()
            .and_then(|text| parse_override(&text));
        Self {
            inner: Mutex::new(Inner {
                override_,
                ..Inner::default()
            }),
            ticked: Condvar::new(),
            run,
            idle_seconds,
            gated_uids,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A thread that panicked while holding the lock changed at most one
        // field; the state is still usable, and stopping would help nobody.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn may_override(&self, peer: u32, desk_uid: Option<u32>) -> bool {
        !self.gated_uids.contains(&peer) && (peer == 0 || Some(peer) == desk_uid)
    }

    fn may_report_idle(&self, peer: u32, desk_uid: Option<u32>) -> bool {
        !self.gated_uids.contains(&peer) && Some(peer) == desk_uid
    }

    /// Answers `request` from `peer`. `wake` asks the decision loop to run
    /// now; `now` is epoch seconds.
    pub fn handle(&self, request: &Request, peer: Peer, now: u64, wake: &dyn Fn()) -> Response {
        match request {
            Request::Status => self.status_response(),
            Request::Hello => Response {
                idle_seconds: Some(self.idle_seconds),
                version: Some(crate::VERSION.to_string()),
                ..Response::ok()
            },
            Request::Idle { idle } => {
                let changed = {
                    let mut inner = self.lock();
                    if !self.may_report_idle(peer.uid, inner.desk_uid) {
                        // Whatever this user said before no longer stands.
                        inner.idle.remove(&peer.uid);
                        return Response::error(
                            "idle reports are taken only from the user at the desk",
                        );
                    }
                    let before = inner.idle.get(&peer.uid).map(|r| r.idle);
                    inner.idle.insert(
                        peer.uid,
                        IdleReport {
                            idle: *idle,
                            at: Instant::now(),
                            connection: peer.connection,
                        },
                    );
                    before.unwrap_or(false) != *idle
                };
                if changed {
                    wake();
                }
                Response::ok()
            }
            Request::Override { mode, seconds } => {
                let expiry = match seconds {
                    Some(seconds) => now.saturating_add(*seconds).max(1),
                    None => 0,
                };
                self.steer(
                    peer,
                    Some(Override {
                        mode: *mode,
                        expiry,
                    }),
                    wake,
                )
            }
            Request::Auto => self.steer(peer, None, wake),
        }
    }

    fn steer(&self, peer: Peer, override_: Option<Override>, wake: &dyn Fn()) -> Response {
        let seq = {
            let mut inner = self.lock();
            if !self.may_override(peer.uid, inner.desk_uid) {
                return Response::error(if self.gated_uids.contains(&peer.uid) {
                    GATED
                } else {
                    NOT_THE_DESK
                });
            }
            if let Err(e) = self.persist(override_) {
                return Response::error(format!("can't record the override: {e}"));
            }
            inner.override_ = override_;
            inner.asked += 1;
            inner.asked
        };
        wake();
        let inner = self.lock();
        let (inner, _) = self
            .ticked
            .wait_timeout_while(inner, ACT_WAIT, |inner| inner.served < seq)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drop(inner);
        self.status_response()
    }

    fn status_response(&self) -> Response {
        let inner = self.lock();
        match inner.status.clone() {
            // The override as it stands now, which may be newer than the
            // verdict, and which a safety block's reason does not mention.
            Some(status) => Response::status(Status {
                override_: inner.override_.map(Into::into),
                ..status
            }),
            None => Response::error(NO_STATE),
        }
    }

    fn persist(&self, override_: Option<Override>) -> std::io::Result<()> {
        let path = self.run.join("override");
        match override_ {
            Some(over) => {
                let tmp = self.run.join("override.tmp");
                std::fs::write(&tmp, format!("{} {}\n", over.mode.word(), over.expiry))?;
                std::fs::rename(tmp, path)
            }
            None => match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }

    /// A connection closed: what its agent reported stops counting at once.
    /// Returns whether anything was dropped.
    pub fn disconnected(&self, connection: u64) -> bool {
        let mut inner = self.lock();
        let before = inner.idle.len();
        inner
            .idle
            .retain(|_, report| report.connection != connection);
        inner.idle.len() != before
    }

    /// The start of a tick: records whose session is at the desk, and hands
    /// over the override and whether that user's agent vouches for idle.
    pub fn begin_tick(&self, desk_uid: Option<u32>) -> TickView {
        let mut inner = self.lock();
        inner.desk_uid = desk_uid;
        // Only the desk's own user is believed, and only for a while.
        inner
            .idle
            .retain(|uid, report| Some(*uid) == desk_uid && report.at.elapsed() < IDLE_REPORT_TTL);
        let idle = desk_uid
            .and_then(|uid| inner.idle.get(&uid))
            .is_some_and(|report| report.idle);
        TickView {
            override_: inner.override_,
            idle,
            seq: inner.asked,
        }
    }

    /// Drops `expired` unless a newer override has replaced it meanwhile.
    pub fn drop_override(&self, expired: Override) {
        let mut inner = self.lock();
        if inner.override_ == Some(expired) {
            inner.override_ = None;
            let _ = self.persist(None);
        }
    }

    /// The end of a tick: publishes the verdict and releases the requests the
    /// tick had seen.
    pub fn end_tick(&self, view: TickView, status: Status) {
        let mut inner = self.lock();
        inner.status = Some(status);
        inner.served = inner.served.max(view.seq);
        self.ticked.notify_all();
    }

    /// The daemon has stopped: `status` says so until it is back.
    pub fn publish(&self, status: Status) {
        self.lock().status = Some(status);
    }
}

/// `allow 0` or `block 1797844320`: the override file, as the bash version
/// wrote it.
fn parse_override(text: &str) -> Option<Override> {
    let mut fields = text.split_whitespace();
    let mode = match fields.next()? {
        "allow" => Mode::Allow,
        "block" => Mode::Block,
        _ => return None,
    };
    let expiry = fields.next().unwrap_or("0").parse().ok()?;
    Some(Override { mode, expiry })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    /// Writes an executable script for a test to run in place of a program.
    ///
    /// The file is written by another process, not by this one. If this
    /// process held it open for writing, a test on another thread that
    /// started a child at that moment would pass the open file on to it, and
    /// running the script would fail with "Text file busy" until that child
    /// let go.
    #[cfg(target_os = "linux")]
    pub(crate) fn write_script(path: &std::path::Path, text: &str) {
        use std::io::Write as _;
        let mut writer = std::process::Command::new("/bin/sh")
            .args(["-c", "cat >\"$1\" && chmod 0755 \"$1\"", "sh"])
            .arg(path)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        writer
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        assert!(writer.wait().unwrap().success());
    }

    /// A private runtime directory, removed when dropped.
    pub(crate) struct RunDir(pub PathBuf);

    impl RunDir {
        pub(crate) fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "desk-gate-test-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for RunDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const DESK: u32 = 1000;
    const GATED: u32 = 947;
    const NOW: u64 = 1_797_844_320;

    fn peer(uid: u32) -> Peer {
        Peer {
            uid,
            connection: u64::from(uid),
        }
    }

    fn status(reason: &str) -> Status {
        Status {
            verdict: "blocked".to_string(),
            since: NOW,
            reason: reason.to_string(),
            clients: "192.0.2.10".to_string(),
            gpu_fault: None,
            desk: None,
            override_: None,
        }
    }

    /// A control whose "decision loop" finishes a tick whenever it is woken.
    fn control(dir: &RunDir) -> Control {
        let control = Control::new(dir.0.clone(), 600, vec![GATED]);
        let view = control.begin_tick(Some(DESK));
        control.end_tick(view, status("session 2 in use"));
        control
    }

    fn tick(control: &Control) {
        let view = control.begin_tick(Some(DESK));
        let reason = match view.override_ {
            Some(_) => "override",
            None => "session 2 in use",
        };
        control.end_tick(view, status(reason));
    }

    fn ask(control: &Control, uid: u32, request: Request) -> Response {
        control.handle(&request, peer(uid), NOW, &|| tick(control))
    }

    #[test]
    fn anyone_may_ask_for_the_status() {
        let dir = RunDir::new();
        let control = control(&dir);
        for uid in [DESK, GATED, 0, 4242] {
            let response = ask(&control, uid, Request::Status);
            assert_eq!(response.status.unwrap().reason, "session 2 in use");
        }
    }

    #[test]
    fn before_the_first_tick_there_is_no_state() {
        let dir = RunDir::new();
        let control = Control::new(dir.0.clone(), 600, vec![]);
        let response = control.handle(&Request::Status, peer(DESK), NOW, &|| ());
        assert_eq!(response.error.as_deref(), Some("no state yet"));
    }

    // cli.bats: "allow with a duration writes an expiring override".
    #[test]
    fn the_desk_user_sets_an_expiring_override_and_gets_the_new_verdict() {
        let dir = RunDir::new();
        let control = control(&dir);
        let response = ask(
            &control,
            DESK,
            Request::Override {
                mode: Mode::Allow,
                seconds: Some(7200),
            },
        );
        assert_eq!(response.status.unwrap().reason, "override");
        assert_eq!(
            std::fs::read_to_string(dir.0.join("override")).unwrap(),
            format!("allow {}\n", NOW + 7200)
        );
    }

    #[test]
    fn the_status_names_the_override_even_when_the_reason_does_not() {
        let dir = RunDir::new();
        let control = control(&dir);
        assert_eq!(
            ask(&control, DESK, Request::Status)
                .status
                .unwrap()
                .override_,
            None
        );
        // A safety rule holds the gate shut whatever the override says.
        let cooling = |control: &Control| {
            let view = control.begin_tick(Some(DESK));
            control.end_tick(view, status("GPU reset cooldown"));
        };
        let answer = control
            .handle(
                &Request::Override {
                    mode: Mode::Allow,
                    seconds: Some(7200),
                },
                peer(DESK),
                NOW,
                &|| cooling(&control),
            )
            .status
            .unwrap();
        assert_eq!(answer.reason, "GPU reset cooldown");
        let expected = Some(crate::protocol::OverrideStatus {
            mode: Mode::Allow,
            until: Some(NOW + 7200),
        });
        assert_eq!(answer.override_, expected);
        // Anyone who asks is told, as with the rest of the status.
        assert_eq!(
            ask(&control, 4242, Request::Status)
                .status
                .unwrap()
                .override_,
            expected
        );

        let answer = control.handle(
            &Request::Override {
                mode: Mode::Block,
                seconds: None,
            },
            peer(DESK),
            NOW,
            &|| cooling(&control),
        );
        assert_eq!(
            answer.status.unwrap().override_,
            Some(crate::protocol::OverrideStatus {
                mode: Mode::Block,
                until: None,
            })
        );
        ask(&control, DESK, Request::Auto);
        assert_eq!(
            ask(&control, DESK, Request::Status)
                .status
                .unwrap()
                .override_,
            None
        );
    }

    #[test]
    fn root_may_override_and_without_a_duration_it_does_not_expire() {
        let dir = RunDir::new();
        let control = control(&dir);
        let response = ask(
            &control,
            0,
            Request::Override {
                mode: Mode::Block,
                seconds: None,
            },
        );
        assert!(response.ok);
        assert_eq!(
            std::fs::read_to_string(dir.0.join("override")).unwrap(),
            "block 0\n"
        );
    }

    // cli.bats: "auto drops the override".
    #[test]
    fn auto_drops_the_override() {
        let dir = RunDir::new();
        std::fs::write(dir.0.join("override"), "block 0\n").unwrap();
        let control = control(&dir);
        assert_eq!(
            control.begin_tick(Some(DESK)).override_,
            Some(Override {
                mode: Mode::Block,
                expiry: 0
            })
        );
        let response = ask(&control, DESK, Request::Auto);
        assert_eq!(response.status.unwrap().reason, "session 2 in use");
        assert!(!dir.0.join("override").exists());
    }

    #[test]
    fn an_override_survives_a_restart_of_the_daemon() {
        let dir = RunDir::new();
        ask(
            &control(&dir),
            DESK,
            Request::Override {
                mode: Mode::Allow,
                seconds: None,
            },
        );
        let restarted = Control::new(dir.0.clone(), 600, vec![]);
        assert_eq!(
            restarted.begin_tick(None).override_,
            Some(Override {
                mode: Mode::Allow,
                expiry: 0
            })
        );
    }

    #[test]
    fn a_gated_user_may_not_override_even_as_the_desk_user_or_root() {
        let dir = RunDir::new();
        for gated in [GATED, DESK, 0] {
            let control = Control::new(dir.0.clone(), 600, vec![gated]);
            tick(&control);
            let response = control.handle(
                &Request::Override {
                    mode: Mode::Allow,
                    seconds: None,
                },
                peer(gated),
                NOW,
                &|| panic!("a refused request must not wake the daemon"),
            );
            assert!(!response.ok);
            assert!(response.error.unwrap().contains("gated user"));
            assert!(!dir.0.join("override").exists());
        }
    }

    #[test]
    fn another_user_may_not_override() {
        let dir = RunDir::new();
        let control = control(&dir);
        for request in [
            Request::Override {
                mode: Mode::Allow,
                seconds: None,
            },
            Request::Auto,
        ] {
            let response = control.handle(&request, peer(4242), NOW, &|| panic!("woken"));
            assert!(!response.ok);
            assert!(response.error.unwrap().contains("user at the desk"));
        }
        assert_eq!(control.begin_tick(Some(DESK)).override_, None);
    }

    #[test]
    fn with_nobody_at_the_desk_only_root_may_override() {
        let dir = RunDir::new();
        let control = Control::new(dir.0.clone(), 600, vec![]);
        let view = control.begin_tick(None);
        control.end_tick(view, status("no graphical session"));
        let request = Request::Override {
            mode: Mode::Block,
            seconds: None,
        };
        assert!(!control.handle(&request, peer(DESK), NOW, &|| ()).ok);
        let woken = std::cell::Cell::new(false);
        let response = control.handle(&request, peer(0), NOW, &|| {
            woken.set(true);
            let view = control.begin_tick(None);
            control.end_tick(view, status("override"));
        });
        assert!(response.ok && woken.get());
    }

    #[test]
    fn an_idle_report_counts_only_from_the_desk_user() {
        let dir = RunDir::new();
        let control = control(&dir);
        assert!(!control.begin_tick(Some(DESK)).idle);

        let other = control.handle(&Request::Idle { idle: true }, peer(4242), NOW, &|| ());
        assert!(!other.ok);
        assert!(!control.begin_tick(Some(DESK)).idle);
        let gated = control.handle(&Request::Idle { idle: true }, peer(GATED), NOW, &|| ());
        assert!(!gated.ok);
        let root = control.handle(&Request::Idle { idle: true }, peer(0), NOW, &|| ());
        assert!(!root.ok);

        let woken = std::cell::Cell::new(0);
        let wake = || woken.set(woken.get() + 1);
        assert!(
            control
                .handle(&Request::Idle { idle: true }, peer(DESK), NOW, &wake)
                .ok
        );
        assert!(control.begin_tick(Some(DESK)).idle);
        // Repeating it keeps it alive without waking the loop each time.
        assert!(
            control
                .handle(&Request::Idle { idle: true }, peer(DESK), NOW, &wake)
                .ok
        );
        assert_eq!(woken.get(), 1);
        assert!(
            control
                .handle(&Request::Idle { idle: false }, peer(DESK), NOW, &wake)
                .ok
        );
        assert_eq!(woken.get(), 2);
        assert!(!control.begin_tick(Some(DESK)).idle);
    }

    #[test]
    fn a_gated_desk_user_is_not_believed_about_idle() {
        let dir = RunDir::new();
        let control = Control::new(dir.0.clone(), 600, vec![DESK]);
        control.begin_tick(Some(DESK));
        assert!(
            !control
                .handle(&Request::Idle { idle: true }, peer(DESK), NOW, &|| ())
                .ok
        );
        assert!(!control.begin_tick(Some(DESK)).idle);
    }

    #[test]
    fn an_idle_report_stops_counting_when_someone_else_takes_the_desk() {
        let dir = RunDir::new();
        let control = control(&dir);
        control.handle(&Request::Idle { idle: true }, peer(DESK), NOW, &|| ());
        assert!(!control.begin_tick(Some(1001)).idle);
        // And it does not come back when the first user returns.
        assert!(!control.begin_tick(Some(DESK)).idle);
    }

    #[test]
    fn an_idle_report_stops_counting_when_its_agent_disconnects() {
        let dir = RunDir::new();
        let control = control(&dir);
        control.handle(&Request::Idle { idle: true }, peer(DESK), NOW, &|| ());
        assert!(!control.disconnected(999));
        assert!(control.begin_tick(Some(DESK)).idle);
        assert!(control.disconnected(u64::from(DESK)));
        assert!(!control.begin_tick(Some(DESK)).idle);
    }

    #[test]
    fn an_idle_report_that_is_not_repeated_lapses() {
        let dir = RunDir::new();
        let control = control(&dir);
        control.handle(&Request::Idle { idle: true }, peer(DESK), NOW, &|| ());
        let Some(long_ago) = Instant::now().checked_sub(IDLE_REPORT_TTL) else {
            return; // a machine up for under a minute can't express it
        };
        control.lock().idle.get_mut(&DESK).unwrap().at = long_ago;
        assert!(!control.begin_tick(Some(DESK)).idle);
    }

    #[test]
    fn hello_tells_the_agent_the_idle_threshold() {
        let dir = RunDir::new();
        let response = control(&dir).handle(&Request::Hello, peer(DESK), NOW, &|| ());
        assert_eq!(response.idle_seconds, Some(600));
        assert_eq!(response.version.as_deref(), Some(crate::VERSION));
    }

    #[test]
    fn an_override_waits_for_a_tick_that_saw_it() {
        let dir = RunDir::new();
        let control = Arc::new(control(&dir));
        // A tick already under way when the request arrives has not seen it.
        let stale = control.begin_tick(Some(DESK));
        let ticker = {
            let control = Arc::clone(&control);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                control.end_tick(stale, status("session 2 in use"));
                std::thread::sleep(Duration::from_millis(100));
                tick(&control);
            })
        };
        let response = control.handle(
            &Request::Override {
                mode: Mode::Allow,
                seconds: None,
            },
            peer(DESK),
            NOW,
            &|| (),
        );
        ticker.join().unwrap();
        assert_eq!(response.status.unwrap().reason, "override");
    }

    #[test]
    fn dropping_an_expired_override_leaves_a_newer_one() {
        let dir = RunDir::new();
        let control = control(&dir);
        let old = Override {
            mode: Mode::Allow,
            expiry: NOW - 1,
        };
        ask(
            &control,
            DESK,
            Request::Override {
                mode: Mode::Block,
                seconds: None,
            },
        );
        control.drop_override(old);
        assert!(control.begin_tick(Some(DESK)).override_.is_some());
        control.drop_override(Override {
            mode: Mode::Block,
            expiry: 0,
        });
        assert!(control.begin_tick(Some(DESK)).override_.is_none());
        assert!(!dir.0.join("override").exists());
    }

    #[test]
    fn the_override_file_is_the_bash_versions() {
        assert_eq!(
            parse_override("allow 0\n"),
            Some(Override {
                mode: Mode::Allow,
                expiry: 0
            })
        );
        assert_eq!(
            parse_override("block 12"),
            Some(Override {
                mode: Mode::Block,
                expiry: 12
            })
        );
        assert_eq!(parse_override("open 0"), None);
        assert_eq!(parse_override("allow soon"), None);
        assert_eq!(parse_override(""), None);
    }
}
