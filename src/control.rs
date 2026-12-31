//! What the daemon is told over its socket, and who may tell it.
//!
//! [`Control`] is the state the socket's threads and the decision loop share:
//! the override, the agents' idle reports, and the last verdict for `status`.
//! [`Control::handle`] answers one request from one peer. The peer's uid
//! comes from the socket (`SO_PEERCRED`), never from the request:
//!
//! - anyone may ask for the status, and whom the gate refused;
//! - an idle report counts only from the user whose session is at the desk;
//! - an override is taken only from that user or root, and so is a change to
//!   the settings;
//! - a gated user may do none of these, even if it is one of those.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::decide::{Mode, Override};
use crate::protocol::{Refusals, Request, Response, Settings, Status};
use crate::settings::Change;

/// An idle report counts for this long after it was last repeated. The agent
/// repeats it every [`IDLE_REPEAT`], from the same loop that watches for
/// input, so an agent that hangs stops vouching for an idle desk.
pub const IDLE_REPORT_TTL: Duration = Duration::from_secs(45);
pub const IDLE_REPEAT: Duration = Duration::from_secs(15);

/// How long `allow`, `block` and `auto` wait for the daemon to act on them
/// before answering with the verdict as it stands.
const ACT_WAIT: Duration = Duration::from_secs(3);

/// How long a change to the settings waits to be made. Loading the firewall
/// table takes longer than renewing it.
const CHANGE_WAIT: Duration = Duration::from_secs(6);

/// Who was refused is read from the firewall at most this often. Anyone may
/// ask, and each reading is a run of the decision loop.
const READING_LASTS: Duration = Duration::from_secs(1);

/// The refusals, as the daemon words them. The CLI adds what to do next.
pub const NOT_THE_DESK: &str = "only the user at the desk, or root, may override the gate";
pub const GATED: &str = "a gated user may not override the gate";
pub const NOT_THE_DESK_SETTINGS: &str =
    "only the user at the desk, or root, may change the settings";
pub const GATED_SETTINGS: &str = "a gated user may not change the settings";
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
    /// The settings in force, as `settings` answers.
    settings: Option<Settings>,
    /// How long without input counts as idle, and who is gated: both change
    /// with the settings.
    idle_seconds: u64,
    gated_uids: Vec<u32>,
    /// What each agent's connection was told counts as idle.
    told: HashMap<u64, u64>,
    /// Changes the decision loop has not taken up yet.
    changes: VecDeque<Asked>,
    /// What came of each, for the thread that is waiting to answer.
    outcomes: HashMap<u64, Option<Result<(), String>>>,
    /// Someone is waiting to hear whom the gate refused.
    refusals_wanted: bool,
    /// The last reading of it, and when that was.
    refusals: Option<(Instant, Result<Refusals, String>)>,
}

/// A change to the settings that someone who may has asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    id: u64,
    pub change: Change,
    /// Who asked, for the log.
    pub uid: u32,
}

impl Inner {
    fn may_override(&self, peer: u32) -> bool {
        !self.gated_uids.contains(&peer) && (peer == 0 || Some(peer) == self.desk_uid)
    }

    fn may_report_idle(&self, peer: u32) -> bool {
        !self.gated_uids.contains(&peer) && Some(peer) == self.desk_uid
    }
}

pub struct Control {
    inner: Mutex<Inner>,
    ticked: Condvar,
    /// Where the override is kept (`<run>/override`), so it survives a
    /// restart of the daemon but not a reboot.
    run: PathBuf,
}

/// What a tick takes from the shared state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickView {
    pub override_: Option<Override>,
    /// The desk's own agent currently reports it idle.
    pub idle: bool,
    /// Someone asks whom the gate refused.
    pub refusals: bool,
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
                idle_seconds,
                gated_uids,
                ..Inner::default()
            }),
            ticked: Condvar::new(),
            run,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A thread that panicked while holding the lock changed at most one
        // field; the state is still usable, and stopping would help nobody.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Answers `request` from `peer`. `wake` asks the decision loop to run
    /// now; `now` is epoch seconds.
    pub fn handle(&self, request: &Request, peer: Peer, now: u64, wake: &dyn Fn()) -> Response {
        match request {
            Request::Status => self.status_response(),
            Request::Hello => {
                let mut inner = self.lock();
                let idle_seconds = inner.idle_seconds;
                inner.told.insert(peer.connection, idle_seconds);
                Response {
                    idle_seconds: Some(idle_seconds),
                    version: Some(crate::VERSION.to_string()),
                    ..Response::ok()
                }
            }
            Request::Idle { idle } => {
                let (changed, idle_seconds) = {
                    let mut inner = self.lock();
                    if !inner.may_report_idle(peer.uid) {
                        // Whatever this user said before no longer stands.
                        inner.idle.remove(&peer.uid);
                        return Response::error(
                            "idle reports are taken only from the user at the desk",
                        );
                    }
                    // An agent that still watches for another length of
                    // time says nothing about this one: in use, until it
                    // has started over.
                    let idle_seconds = inner.idle_seconds;
                    let idle = *idle
                        && inner
                            .told
                            .get(&peer.connection)
                            .is_none_or(|told| *told == idle_seconds);
                    let before = inner.idle.get(&peer.uid).map(|r| r.idle);
                    inner.idle.insert(
                        peer.uid,
                        IdleReport {
                            idle,
                            at: Instant::now(),
                            connection: peer.connection,
                        },
                    );
                    (before.unwrap_or(false) != idle, idle_seconds)
                };
                if changed {
                    wake();
                }
                Response {
                    idle_seconds: Some(idle_seconds),
                    ..Response::ok()
                }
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
            Request::Settings => self.settings_response(),
            Request::Refusals => self.refusals_response(wake),
            Request::Add { .. }
            | Request::Remove { .. }
            | Request::Label { .. }
            | Request::Set { .. } => match Change::of(request) {
                Some(change) => self.change(peer, change, wake),
                None => Response::error("not a change"),
            },
        }
    }

    fn settings_response(&self) -> Response {
        match self.lock().settings.clone() {
            Some(settings) => Response {
                settings: Some(settings),
                ..Response::ok()
            },
            None => Response::error(NO_STATE),
        }
    }

    /// Has the decision loop read whom the gate refused, unless it just did.
    fn refusals_response(&self, wake: &dyn Fn()) -> Response {
        let recent = |inner: &Inner| {
            inner
                .refusals
                .as_ref()
                .filter(|(at, _)| at.elapsed() < READING_LASTS)
                .map(|(_, read)| read.clone())
        };
        let mut read = {
            let mut inner = self.lock();
            let read = recent(&inner);
            inner.refusals_wanted |= read.is_none();
            read
        };
        if read.is_none() {
            wake();
            let (inner, _) = self
                .ticked
                .wait_timeout_while(self.lock(), ACT_WAIT, |inner| recent(inner).is_none())
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            read = recent(&inner);
        }
        match read {
            Some(Ok(refusals)) => Response {
                refusals: Some(refusals),
                ..Response::ok()
            },
            Some(Err(why)) => Response::error(why),
            None => Response::error("the daemon is busy: try again"),
        }
    }

    /// What the decision loop read of whom the gate refused.
    pub fn set_refusals(&self, read: Result<Refusals, String>) {
        self.lock().refusals = Some((Instant::now(), read));
        self.ticked.notify_all();
    }

    /// Hands a change to the decision loop, which alone touches the
    /// firewall, and answers with what came of it.
    fn change(&self, peer: Peer, change: Change, wake: &dyn Fn()) -> Response {
        let id = {
            let mut inner = self.lock();
            if inner.gated_uids.contains(&peer.uid) {
                return Response::error(GATED_SETTINGS);
            }
            if !inner.may_override(peer.uid) {
                return Response::error(NOT_THE_DESK_SETTINGS);
            }
            inner.asked += 1;
            let id = inner.asked;
            inner.outcomes.insert(id, None);
            inner.changes.push_back(Asked {
                id,
                change,
                uid: peer.uid,
            });
            id
        };
        wake();
        let inner = self.lock();
        let (mut inner, _) = self
            .ticked
            .wait_timeout_while(inner, CHANGE_WAIT, |inner| {
                matches!(inner.outcomes.get(&id), Some(None))
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let outcome = inner.outcomes.remove(&id).flatten();
        let queued = inner.changes.len();
        inner.changes.retain(|asked| asked.id != id);
        let withdrawn = inner.changes.len() != queued;
        drop(inner);
        match outcome {
            Some(Ok(())) => self.settings_response(),
            Some(Err(why)) => Response::error(why),
            None if withdrawn => {
                Response::error("the daemon is busy, and nothing was changed: try again")
            }
            None => Response::error(
                "the daemon is still making the change: look at the settings in a moment",
            ),
        }
    }

    /// The next change to make, for the decision loop.
    pub fn next_change(&self) -> Option<Asked> {
        self.lock().changes.pop_front()
    }

    /// The settings now in force.
    pub fn set_settings(&self, settings: Settings, idle_seconds: u64, gated_uids: Vec<u32>) {
        let mut inner = self.lock();
        if inner.idle_seconds != idle_seconds {
            // Reports made for another length of time.
            inner.idle.clear();
            inner.idle_seconds = idle_seconds;
        }
        inner.gated_uids = gated_uids;
        inner.settings = Some(settings);
    }

    /// Answers whoever asked for the change, if they are still waiting.
    pub fn answer_change(&self, asked: &Asked, outcome: Result<(), String>) {
        if let Some(waiting) = self.lock().outcomes.get_mut(&asked.id) {
            *waiting = Some(outcome);
        }
        self.ticked.notify_all();
    }

    fn steer(&self, peer: Peer, override_: Option<Override>, wake: &dyn Fn()) -> Response {
        let seq = {
            let mut inner = self.lock();
            if !inner.may_override(peer.uid) {
                return Response::error(if inner.gated_uids.contains(&peer.uid) {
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
        inner.told.remove(&connection);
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
            refusals: std::mem::take(&mut inner.refusals_wanted),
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

/// `allow 0` or `block 1797844320`: what the override file holds.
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
    fn the_override_file_is_a_mode_and_when_it_ends() {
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

    /// Asks for a change, with a decision loop that makes it at once.
    fn change(control: &Control, peer: Peer, request: &Request) -> (Response, bool) {
        let made = std::cell::Cell::new(false);
        let response = control.handle(request, peer, NOW, &|| {
            while let Some(asked) = control.next_change() {
                assert_eq!(asked.uid, peer.uid);
                made.set(true);
                control.answer_change(&asked, Ok(()));
            }
        });
        (response, made.get())
    }

    fn settings() -> Settings {
        crate::settings::tests::store(&RunDir::new(), "").view()
    }

    fn changes() -> [Request; 4] {
        use crate::protocol::{List, Number};
        let value = "192.0.2.20".to_string();
        [
            Request::Add {
                list: List::Sources,
                value: value.clone(),
            },
            Request::Remove {
                list: List::Sources,
                value: value.clone(),
            },
            Request::Label {
                list: List::Sources,
                value,
                label: Some("NAS".to_string()),
            },
            Request::Set {
                setting: Number::IdleMinutes,
                value: Some(5),
            },
        ]
    }

    #[test]
    fn the_desk_and_root_may_change_the_settings_and_nobody_else() {
        let dir = RunDir::new();
        let control = control(&dir);
        control.set_settings(settings(), 600, vec![GATED]);
        let refused = |peer: Peer, request: &Request, why: &str| {
            let (response, made) = change(&control, peer, request);
            assert_eq!(response.error.as_deref(), Some(why), "{request:?}");
            assert!(!made);
        };
        let allowed = |peer: Peer, request: &Request| {
            let (response, made) = change(&control, peer, request);
            assert!(response.ok && made, "{request:?}: {response:?}");
            assert!(response.settings.is_some());
        };
        for request in &changes() {
            allowed(peer(DESK), request);
            allowed(peer(0), request);
            refused(peer(4242), request, NOT_THE_DESK_SETTINGS);
            refused(peer(GATED), request, GATED_SETTINGS);
        }
    }

    #[test]
    fn anyone_may_read_the_settings() {
        let dir = RunDir::new();
        let control = control(&dir);
        assert!(!ask(&control, 4242, Request::Settings).ok);
        control.set_settings(settings(), 600, vec![GATED]);
        for uid in [DESK, GATED, 0, 4242] {
            assert!(ask(&control, uid, Request::Settings).settings.is_some());
        }
    }

    // The agent watches for the length of time it was told; until it has
    // asked again, its "idle" is about the old one.
    #[test]
    fn an_idle_report_for_another_length_of_time_does_not_count() {
        let dir = RunDir::new();
        let control = control(&dir);
        let idle = Request::Idle { idle: true };
        assert_eq!(ask(&control, DESK, Request::Hello).idle_seconds, Some(600));
        ask(&control, DESK, idle.clone());
        assert!(control.begin_tick(Some(DESK)).idle);

        control.set_settings(settings(), 1800, vec![]);
        assert!(!control.begin_tick(Some(DESK)).idle);
        let answer = ask(&control, DESK, idle.clone());
        assert_eq!(answer.idle_seconds, Some(1800));
        assert!(!control.begin_tick(Some(DESK)).idle);

        ask(&control, DESK, Request::Hello);
        ask(&control, DESK, idle);
        assert!(control.begin_tick(Some(DESK)).idle);
    }
}
