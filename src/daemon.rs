//! The daemon's loop body: read the machine, decide, enforce, report.
//!
//! [`Daemon::tick`] is everything that happens on one pass. It is generic
//! over the backends, so it is tested here against fakes, with the time
//! passed in. The Linux program around it (sockets, signals, threads) lives
//! in `cli`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::clock::LocalTime;
use crate::control::{Asked, Control};
use crate::decide::{Decision, Desk, Inputs, Limits, Reason, Session, Verdict, decide, desk_alone};
use crate::gpu;
use crate::platform::{BackendError, Enforcer, GpuFaultProbe, MemoryProbe, Result, SessionProbe};
use crate::protocol::{DeskStatus, GpuFault, Refusals, Status};
use crate::ruleset::REMEMBERED;
use crate::settings::{Change, Store};
use crate::state::{STOPPED, State};

/// What the daemon works to. With a [`Store`] these are its settings, and
/// change with them.
pub struct Settings {
    pub limits: Limits,
    pub drain_seconds: u64,
    /// 0 turns the heartbeat line off.
    pub heartbeat_seconds: u64,
    /// The gated clients, as `status` names them.
    pub clients: String,
    /// The runtime directory: the state file and the last GPU fault.
    pub run: PathBuf,
}

pub struct Backends<E, S, M, G> {
    pub enforcer: E,
    pub session: S,
    pub memory: M,
    pub gpu: G,
}

pub struct Daemon<E, S, M, G> {
    backends: Backends<E, S, M, G>,
    settings: Settings,
    control: Arc<Control>,
    /// The settings files. Without them nothing can be changed.
    store: Option<Store>,
    /// When the table was last put in place for another gate. Its clients'
    /// connections get the whole drain time from then.
    regated: u64,
    /// Since when the table has counted refusals: loading it starts again.
    counting: Option<u64>,
    /// What came of the changes made in this pass. Whoever asked hears it
    /// once the pass is over and `status` shows the change.
    answers: Vec<(Asked, std::result::Result<(), String>)>,
    time: Box<dyn LocalTime>,
    /// Where the log lines go; the journal, through stdout.
    say: Box<dyn FnMut(&str)>,
    last: Option<(Verdict, String)>,
    since: u64,
    beat: u64,
    memory_blocked: bool,
    gpu_fault: Option<f64>,
    gpu_warned: bool,
    session_warned: bool,
    state_warned: bool,
    leaked: bool,
}

enum Action {
    HoldOpen,
    Close(Duration),
}

impl<E: Enforcer, S: SessionProbe, M: MemoryProbe, G: GpuFaultProbe> Daemon<E, S, M, G> {
    pub fn new(
        backends: Backends<E, S, M, G>,
        settings: Settings,
        control: Arc<Control>,
        time: Box<dyn LocalTime>,
        say: Box<dyn FnMut(&str)>,
    ) -> Self {
        // A fault seen before a restart still counts for its cooldown.
        let gpu_fault = std::fs::read_to_string(settings.run.join("gpu-reset-last-event"))
            .ok()
            .and_then(|text| text.trim().parse().ok());
        Self {
            backends,
            settings,
            control,
            store: None,
            regated: 0,
            counting: None,
            answers: Vec::new(),
            time,
            say,
            last: None,
            since: 0,
            beat: 0,
            memory_blocked: false,
            gpu_fault,
            gpu_warned: false,
            session_warned: false,
            state_warned: false,
            leaked: false,
        }
    }

    /// Works to `store`'s settings, and lets them be changed.
    pub fn with_store(mut self, store: Store) -> Self {
        self.store = Some(store);
        self.adopt();
        self
    }

    /// Takes over the store's settings, whatever they now are.
    fn adopt(&mut self) {
        let Some(store) = &self.store else { return };
        let effective = store.effective();
        self.settings.limits = effective.limits;
        self.settings.drain_seconds = effective.config.drain_seconds;
        self.settings.clients = effective.config.clients();
        self.control.set_settings(
            store.view(),
            effective.config.idle_minutes.saturating_mul(60),
            effective.gated,
        );
    }

    /// Makes the changes that have been asked for, one by one. An error means
    /// the enforcement could not be put right.
    fn make_changes(&mut self, desk: Option<Option<u32>>, now: u64) -> Result<()> {
        while let Some(asked) = self.control.next_change() {
            let outcome = match self.make_change(&asked.change, desk, now) {
                Ok(outcome) => outcome,
                Err(e) => {
                    self.answers.push((asked, Ok(())));
                    return Err(e);
                }
            };
            match &outcome {
                Ok(true) => (self.say)(&format!(
                    "settings changed by uid {}: {}",
                    asked.uid, asked.change
                )),
                Ok(false) => {}
                Err(why) => (self.say)(&format!(
                    "settings not changed for uid {} ({}): {why}",
                    asked.uid, asked.change
                )),
            }
            self.answers.push((asked, outcome.map(|_| ())));
        }
        Ok(())
    }

    /// One change: the gate first, then the file, then what the daemon works
    /// to. A gate the firewall won't take, or a file that can't be written,
    /// leaves everything as it was. True if something changed.
    fn make_change(
        &mut self,
        change: &Change,
        desk: Option<Option<u32>>,
        now: u64,
    ) -> Result<std::result::Result<bool, String>> {
        let Some(store) = &mut self.store else {
            return Ok(Err("this daemon's settings can't be changed".to_string()));
        };
        let edit = match store.changed(change, desk) {
            Ok(Some(edit)) => edit,
            Ok(None) => return Ok(Ok(false)),
            Err(why) => return Ok(Err(why)),
        };
        let before = store.effective().gate;
        let after = store.effective_with(&edit).gate;
        let regate = before != after;
        let enforcer = &mut self.backends.enforcer;
        if regate {
            self.regated = now;
            self.counting = None;
        }
        let kept = if regate
            && let Err(e) = enforcer
                .regate(after)
                .and_then(|()| enforcer.load_blocked())
        {
            Err(format!("the firewall would not take it ({e})"))
        } else {
            store.keep(edit)
        };
        if let Err(why) = kept {
            if regate {
                enforcer.regate(before)?;
                enforcer.load_blocked()?;
            }
            return Ok(Err(format!("{why}; nothing was changed")));
        }
        self.adopt();
        Ok(Ok(true))
    }

    /// What is left of the time the clients' connections are given: from the
    /// block, or from when the table was put in place for another gate, if
    /// that was later.
    fn drain_left(&self, now: u64) -> u64 {
        let held = now.saturating_sub(self.since.max(self.regated));
        self.settings.drain_seconds.saturating_sub(held)
    }

    /// Puts the enforcement in place, blocked, before anything is decided.
    pub fn start(&mut self) -> Result<()> {
        self.counting = None;
        self.backends.enforcer.load_blocked()
    }

    /// One pass. An error means the enforcement could not be put right, and
    /// the daemon should stop: restarting is how it retries.
    pub fn tick(&mut self, now: u64) -> Result<()> {
        let done = self.pass(now);
        for (asked, outcome) in std::mem::take(&mut self.answers) {
            let outcome = match &done {
                Ok(()) => outcome,
                Err(e) => Err(format!("the gate failed: {e}")),
            };
            self.control.answer_change(&asked, outcome);
        }
        done
    }

    fn pass(&mut self, now: u64) -> Result<()> {
        match self.backends.gpu.last_fault() {
            Ok(seen) => {
                self.gpu_warned = false;
                self.note_fault(seen);
            }
            Err(e) if !self.gpu_warned => {
                (self.say)(&format!(
                    "warning: GPU reset journal reader unavailable; cooldown detection paused ({e})"
                ));
                self.gpu_warned = true;
            }
            Err(_) => {}
        }
        let memory_mib = self.backends.memory.available_mib().ok();
        let session = match self.backends.session.desk() {
            Ok(session) => {
                self.session_warned = false;
                Ok(session)
            }
            Err(e) => {
                if !self.session_warned {
                    (self.say)(&format!("warning: can't read the session state: {e}"));
                    self.session_warned = true;
                }
                Err(e)
            }
        };
        self.make_changes(
            session
                .as_ref()
                .ok()
                .map(|desk| desk.as_ref().map(|desk| desk.uid)),
            now,
        )?;
        let view = self.control.begin_tick(
            session
                .as_ref()
                .ok()
                .and_then(|s| s.as_ref())
                .map(|s| s.uid),
        );
        let desk = match session {
            Err(_) => Desk::Unreadable,
            Ok(None) => Desk::Empty,
            Ok(Some(session)) => Desk::Session(Session {
                id: session.id,
                locked: session.locked,
                foreground: session.foreground,
                idle: view.idle,
            }),
        };

        let (desk_verdict, desk_reason) = desk_alone(&desk, &self.settings.limits);
        let desk_status = DeskStatus {
            free: desk_verdict == Verdict::Allow,
            reason: desk_reason.to_string(),
        };
        let Decision {
            verdict,
            reason,
            expired_override,
        } = decide(
            &Inputs {
                now,
                memory_mib,
                memory_blocked: self.memory_blocked,
                gpu_fault: self.gpu_fault,
                override_: view.override_,
                desk: &desk,
                limits: self.settings.limits,
            },
            self.time.as_ref(),
        );
        if let (Some(mode), Some(expired)) = (expired_override, view.override_) {
            self.control.drop_override(expired);
            (self.say)(&format!("override '{}' expired", mode.word()));
        }
        self.memory_blocked = matches!(reason, Reason::MemoryLow { .. });
        let cooling = reason == Reason::GpuCooldown;
        let reason = reason.to_string();

        let changed = self.last.as_ref() != Some(&(verdict, reason.clone()));
        if self.last.as_ref().map(|(last, _)| *last) != Some(verdict) {
            self.since = now;
            self.leaked = false;
        }
        match verdict {
            Verdict::Allow => {
                self.enforce(Action::HoldOpen)?;
                if changed {
                    (self.say)(&format!("clients allowed: {reason}"));
                }
            }
            Verdict::Block => {
                let drain_left = self.drain_left(now);
                self.enforce(Action::Close(Duration::from_secs(drain_left)))?;
                if changed {
                    (self.say)(&format!("clients blocked: {reason}"));
                    if cooling && let Some(detail) = self.gpu_detail() {
                        (self.say)(&format!("GPU reset cooldown started: {detail}"));
                    }
                }
                // After the drain, nothing from the clients should still be
                // connected. Said once per occurrence, not on every tick.
                if drain_left == 0 {
                    match self.backends.enforcer.connections() {
                        Ok(0) => self.leaked = false,
                        Ok(open) if !self.leaked => {
                            (self.say)(&format!(
                                "warning: clients blocked but have {open} connection(s) open to the gated ports"
                            ));
                            self.leaked = true;
                        }
                        _ => {}
                    }
                }
            }
        }

        let counting = *self.counting.get_or_insert(now);
        if view.refusals {
            let read = self.backends.enforcer.refusals();
            self.control.set_refusals(
                read.map(|refused| Refusals {
                    since: counting.max(now.saturating_sub(REMEMBERED)),
                    refused,
                })
                .map_err(|e| e.to_string()),
            );
        }

        if changed {
            self.beat = now;
        } else if self.settings.heartbeat_seconds > 0
            && now.saturating_sub(self.beat) >= self.settings.heartbeat_seconds
        {
            let open = match self.backends.enforcer.connections() {
                Ok(open) => open.to_string(),
                Err(_) => "an unknown number of".to_string(),
            };
            let mut line = format!(
                "clients still {} since {}: {reason}; {open} connection(s) open",
                verdict.past(),
                self.time.day_hhmm(self.since),
            );
            if cooling && let Some(detail) = self.gpu_detail() {
                line.push_str("; ");
                line.push_str(&detail);
            }
            (self.say)(&line);
            self.beat = now;
        }

        self.last = Some((verdict, reason.clone()));
        let state = State {
            verdict,
            since: self.since,
            reason,
        };
        self.write_state(&state);
        self.control.end_tick(
            view,
            Status {
                verdict: verdict.past().to_string(),
                since: state.since,
                reason: state.reason,
                clients: self.settings.clients.clone(),
                gpu_fault: self.gpu_fault.filter(|_| cooling).map(|at| GpuFault {
                    at,
                    cooldown_seconds: self.settings.limits.gpu_cooldown_seconds,
                }),
                desk: Some(desk_status),
                // Filled in by the control when it answers `status`.
                override_: None,
            },
        );
        Ok(())
    }

    /// On stop: block at once, not when the allow runs out. Established
    /// connections keep whatever drain time they had left.
    pub fn stop(&mut self, now: u64) {
        let drain_left = match self.last {
            Some((Verdict::Block, _)) => self.drain_left(now),
            _ => self.settings.drain_seconds,
        };
        if let Err(e) = self
            .backends
            .enforcer
            .close(Duration::from_secs(drain_left))
        {
            (self.say)(&format!(
                "warning: could not close the gate on stopping: {e}"
            ));
        }
        let state = State {
            verdict: Verdict::Block,
            since: now,
            reason: STOPPED.to_string(),
        };
        self.write_state(&state);
        self.control.publish(Status {
            verdict: state.verdict.past().to_string(),
            since: state.since,
            reason: state.reason,
            clients: self.settings.clients.clone(),
            gpu_fault: None,
            desk: None,
            override_: None,
        });
        (self.say)(&format!("clients blocked: {STOPPED}"));
    }

    /// Renews or shuts the gate. If that fails, the enforcement has probably
    /// been removed from under the daemon (another tool flushed the whole
    /// ruleset), and until it is back nothing is blocked: reload it blocked
    /// at once, then do what was asked.
    fn enforce(&mut self, action: Action) -> Result<()> {
        let enforcer = &mut self.backends.enforcer;
        let apply = |enforcer: &mut E| match action {
            Action::HoldOpen => enforcer.hold_open(),
            Action::Close(drain) => enforcer.close(drain),
        };
        let Err(first) = apply(enforcer) else {
            return Ok(());
        };
        (self.say)(&format!(
            "warning: the firewall table could not be updated ({first}); reloading it blocked"
        ));
        self.counting = None;
        enforcer
            .load_blocked()
            .and_then(|()| apply(enforcer))
            .map_err(|e| BackendError(format!("the firewall table could not be reloaded: {e}")))
    }

    fn note_fault(&mut self, seen: Option<f64>) {
        let newest = gpu::newest(self.gpu_fault, seen);
        if newest != self.gpu_fault {
            self.gpu_fault = newest;
            if let Some(at) = newest {
                let path = self.settings.run.join("gpu-reset-last-event");
                let tmp = self.settings.run.join("gpu-reset-last-event.tmp");
                let _ = std::fs::write(&tmp, format!("{at}\n"))
                    .and_then(|()| std::fs::rename(tmp, path));
            }
        }
    }

    fn gpu_detail(&self) -> Option<String> {
        self.gpu_fault.map(|at| {
            gpu::detail(
                at,
                self.settings.limits.gpu_cooldown_seconds,
                self.time.as_ref(),
            )
        })
    }

    fn write_state(&mut self, state: &State) {
        let path = self.settings.run.join("state");
        let tmp = self.settings.run.join("state.tmp");
        let written = std::fs::write(&tmp, format!("{}\n", state.line()))
            .and_then(|()| std::fs::rename(tmp, &path));
        match written {
            Ok(()) => self.state_warned = false,
            Err(e) if !self.state_warned => {
                (self.say)(&format!("warning: can't write {}: {e}", path.display()));
                self.state_warned = true;
            }
            Err(_) => {}
        }
    }
}

/// What an interrupted write can leave in the runtime directory.
const STALE: [&str; 3] = ["state.tmp", "override.tmp", "gpu-reset-last-event.tmp"];

/// Removes those files from `run`, saying which. Called once, at start. The
/// unit keeps the directory across restarts (so an override survives one),
/// so what is left there stays until the next boot. Only these names are removed, never "everything
/// else": the directory is whatever `DESK_GATE_RUN` says in tests.
pub fn tidy(run: &std::path::Path, say: &mut dyn FnMut(&str)) {
    for name in STALE {
        let path = run.join(name);
        match std::fs::remove_file(&path) {
            Ok(()) => say(&format!(
                "removed {}, left by an interrupted write",
                path.display()
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => say(&format!("warning: can't remove {}: {e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Whole ticks of the daemon, against fake backends.

    use super::*;
    use crate::clock::Utc;
    use crate::control::tests::RunDir;
    use crate::control::{Control, Peer};
    use crate::protocol::{Client, Refused, Request, Response};
    use crate::ruleset::Gate;
    use crate::session::DeskSession;
    use std::cell::RefCell;
    use std::rc::Rc;

    const NOW: u64 = 1_797_844_320; // Mon 09:12 UTC
    const DESK: u32 = 1000;

    /// What the fakes report, and what the enforcer was told. Shared with the
    /// test so it can change the world between ticks.
    struct World {
        calls: Vec<String>,
        fail_updates: u32,
        fail_load: bool,
        connections: usize,
        refusals: std::result::Result<Vec<Refused>, String>,
        session: Option<std::result::Result<Option<DeskSession>, String>>,
        memory_mib: Option<u64>,
        gpu: Option<std::result::Result<Option<f64>, String>>,
        log: Vec<String>,
    }

    impl Default for World {
        fn default() -> Self {
            Self {
                calls: Vec::new(),
                fail_updates: 0,
                fail_load: false,
                connections: 0,
                refusals: Ok(Vec::new()),
                session: None,
                memory_mib: None,
                gpu: None,
                log: Vec::new(),
            }
        }
    }

    #[derive(Clone)]
    struct Fake(Rc<RefCell<World>>);

    impl Enforcer for Fake {
        fn load_blocked(&mut self) -> Result<()> {
            let mut world = self.0.borrow_mut();
            world.calls.push("load".to_string());
            if world.fail_load {
                return Err(BackendError::new("nft: Operation not permitted"));
            }
            Ok(())
        }

        fn regate(&mut self, gate: Gate) -> Result<()> {
            self.0
                .borrow_mut()
                .calls
                .push(format!("gate {:?} {:?}", gate.v4, gate.ports));
            Ok(())
        }

        fn hold_open(&mut self) -> Result<()> {
            self.update("open".to_string())
        }

        fn close(&mut self, drain: Duration) -> Result<()> {
            self.update(format!("close {}", drain.as_secs()))
        }

        fn connections(&mut self) -> Result<usize> {
            Ok(self.0.borrow().connections)
        }

        fn refusals(&mut self) -> Result<Vec<Refused>> {
            let mut world = self.0.borrow_mut();
            world.calls.push("refusals".to_string());
            world.refusals.clone().map_err(BackendError)
        }
    }

    impl Fake {
        fn update(&mut self, call: String) -> Result<()> {
            let mut world = self.0.borrow_mut();
            world.calls.push(call);
            if world.fail_updates > 0 {
                world.fail_updates -= 1;
                return Err(BackendError::new("No such file or directory"));
            }
            Ok(())
        }
    }

    impl SessionProbe for Fake {
        fn desk(&mut self) -> Result<Option<DeskSession>> {
            self.0
                .borrow()
                .session
                .clone()
                .unwrap_or(Ok(None))
                .map_err(BackendError)
        }
    }

    impl MemoryProbe for Fake {
        fn available_mib(&mut self) -> Result<u64> {
            self.0
                .borrow()
                .memory_mib
                .ok_or_else(|| BackendError::new("unreadable"))
        }

        fn installed_mib(&mut self) -> Result<u64> {
            Ok(65_536)
        }
    }

    impl GpuFaultProbe for Fake {
        fn last_fault(&mut self) -> Result<Option<f64>> {
            self.0
                .borrow()
                .gpu
                .clone()
                .unwrap_or(Ok(None))
                .map_err(BackendError)
        }
    }

    struct Rig {
        world: Rc<RefCell<World>>,
        daemon: Daemon<Fake, Fake, Fake, Fake>,
        control: Arc<Control>,
        dir: RunDir,
    }

    impl Rig {
        fn new() -> Self {
            Self::with(RunDir::new(), |_| ())
        }

        fn with(dir: RunDir, adjust: impl FnOnce(&mut Settings)) -> Self {
            let world = Rc::new(RefCell::new(World {
                memory_mib: Some(32_768),
                ..World::default()
            }));
            let fake = Fake(Rc::clone(&world));
            let control = Arc::new(Control::new(dir.0.clone(), 600, vec![]));
            let mut settings = Settings {
                limits: Limits {
                    min_mem_mib: 8192,
                    mem_resume_margin_mib: 2048,
                    gpu_cooldown_seconds: 1800,
                    idle_minutes: 10,
                },
                drain_seconds: 120,
                heartbeat_seconds: 0,
                clients: "192.0.2.10".to_string(),
                run: dir.0.clone(),
            };
            adjust(&mut settings);
            let log = Rc::clone(&world);
            let daemon = Daemon::new(
                Backends {
                    enforcer: fake.clone(),
                    session: fake.clone(),
                    memory: fake.clone(),
                    gpu: fake,
                },
                settings,
                Arc::clone(&control),
                Box::new(Utc),
                Box::new(move |line| log.borrow_mut().log.push(line.to_string())),
            );
            Self {
                world,
                daemon,
                control,
                dir,
            }
        }

        fn in_use(&self) {
            self.world.borrow_mut().session = Some(Ok(Some(DeskSession {
                id: "2".to_string(),
                uid: DESK,
                locked: false,
                foreground: true,
            })));
        }

        fn tick(&mut self, now: u64) {
            self.daemon.tick(now).unwrap();
        }

        fn state(&self) -> String {
            std::fs::read_to_string(self.dir.0.join("state")).unwrap()
        }

        fn log(&self) -> Vec<String> {
            self.world.borrow().log.clone()
        }

        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut self.world.borrow_mut().calls)
        }
    }

    /// A rig whose daemon starts with an override already in the runtime
    /// directory, as after a restart.
    fn rig_with_override(text: &str) -> Rig {
        let dir = RunDir::new();
        std::fs::write(dir.0.join("override"), text).unwrap();
        Rig::with(dir, |_| ())
    }
    #[test]
    fn the_state_file_follows_the_verdict_and_stopping_blocks() {
        let mut rig = Rig::new();
        rig.daemon.start().unwrap();
        rig.tick(NOW);
        assert_eq!(rig.state(), format!("allowed {NOW} no graphical session\n"));
        rig.daemon.stop(NOW + 2);
        assert_eq!(
            rig.state(),
            format!("blocked {} watcher stopped\n", NOW + 2)
        );
        assert_eq!(
            rig.log(),
            [
                "clients allowed: no graphical session",
                "clients blocked: watcher stopped"
            ]
        );
        assert_eq!(rig.calls(), ["load", "open", "close 120"]);
    }
    #[test]
    fn an_allow_override_reads_allowed_since_override() {
        let mut rig = rig_with_override("allow 0\n");
        rig.in_use();
        rig.tick(NOW);
        assert_eq!(rig.state(), format!("allowed {NOW} override\n"));
    }

    /// What `status` says about the desk itself.
    fn desk_of(rig: &Rig) -> DeskStatus {
        let anyone = Peer {
            uid: 4242,
            connection: 9,
        };
        rig.control
            .handle(&Request::Status, anyone, NOW, &|| ())
            .status
            .unwrap()
            .desk
            .unwrap()
    }

    // A tool that holds a block override while it uses the GPU still has to
    // see the person come back: the verdict says only "override".
    #[test]
    fn status_says_what_the_desk_alone_would_under_an_override() {
        let mut rig = rig_with_override("block 0\n");
        rig.tick(NOW);
        assert_eq!(rig.state(), format!("blocked {NOW} override\n"));
        let desk = desk_of(&rig);
        assert!(desk.free);
        assert_eq!(desk.reason, "no graphical session");

        rig.in_use();
        rig.tick(NOW + 1);
        assert_eq!(rig.state(), format!("blocked {NOW} override\n"));
        let desk = desk_of(&rig);
        assert!(!desk.free);
        assert_eq!(desk.reason, "session 2 in use");

        let agent = Peer {
            uid: DESK,
            connection: 7,
        };
        rig.control
            .handle(&Request::Idle { idle: true }, agent, NOW + 1, &|| ());
        rig.tick(NOW + 2);
        let desk = desk_of(&rig);
        assert!(desk.free);
        assert_eq!(desk.reason, "idle for 10+ min");
    }

    #[test]
    fn a_stopped_daemon_says_nothing_about_the_desk() {
        let mut rig = Rig::new();
        rig.daemon.start().unwrap();
        rig.tick(NOW);
        rig.daemon.stop(NOW + 1);
        let anyone = Peer {
            uid: 4242,
            connection: 9,
        };
        let status = rig
            .control
            .handle(&Request::Status, anyone, NOW + 1, &|| ())
            .status
            .unwrap();
        assert_eq!(status.desk, None);
    }
    #[test]
    fn an_expired_override_is_removed_and_said() {
        let mut rig = rig_with_override(&format!("allow {}\n", NOW - 1));
        rig.in_use();
        rig.tick(NOW);
        assert_eq!(
            rig.log(),
            [
                "override 'allow' expired",
                "clients blocked: session 2 in use"
            ]
        );
        assert!(!rig.dir.0.join("override").exists());
        rig.tick(NOW + 15);
        assert_eq!(rig.log().len(), 2);
    }
    #[test]
    fn a_burst_of_reset_events_makes_one_block_and_status_explains_it() {
        let mut rig = rig_with_override("allow 0\n");
        rig.tick(NOW);
        for (tick, fault) in [(1, 10.25), (2, 11.5), (3, 11.5), (4, 9.0)] {
            rig.world.borrow_mut().gpu = Some(Ok(Some(NOW as f64 + fault)));
            rig.tick(NOW + tick * 15);
        }
        let log = rig.log();
        assert_eq!(
            log.iter()
                .filter(|l| l.as_str() == "clients blocked: GPU reset cooldown")
                .count(),
            1
        );
        assert!(
            log.contains(
                &"GPU reset cooldown started: GPU reset at 09:12, cooling down until 09:42"
                    .to_string()
            ),
            "{log:?}"
        );
        // The newest event, not the last one reported.
        assert_eq!(
            std::fs::read_to_string(rig.dir.0.join("gpu-reset-last-event")).unwrap(),
            format!("{}\n", NOW as f64 + 11.5)
        );
        let status = rig
            .control
            .handle(
                &Request::Status,
                Peer {
                    uid: 4242,
                    connection: 9,
                },
                NOW,
                &|| (),
            )
            .status
            .unwrap();
        assert_eq!(status.reason, "GPU reset cooldown");
        assert_eq!(status.gpu_fault.unwrap().at, NOW as f64 + 11.5);
        assert_eq!(
            rig.state(),
            format!("blocked {} GPU reset cooldown\n", NOW + 15)
        );

        // Once the cooldown has run out, the override is honoured again.
        rig.tick(NOW + 12 + 1800);
        assert_eq!(rig.log().last().unwrap(), "clients allowed: override");
    }

    #[test]
    fn a_fault_seen_before_a_restart_still_holds_its_cooldown() {
        let dir = RunDir::new();
        std::fs::write(
            dir.0.join("gpu-reset-last-event"),
            format!("{}.5\n", NOW - 60),
        )
        .unwrap();
        let mut rig = Rig::with(dir, |_| ());
        rig.tick(NOW);
        assert_eq!(rig.log()[0], "clients blocked: GPU reset cooldown");
    }
    #[test]
    fn without_the_kernel_log_it_warns_once_and_honours_the_override() {
        let dir = RunDir::new();
        std::fs::write(dir.0.join("override"), "allow 0\n").unwrap();
        std::fs::write(
            dir.0.join("gpu-reset-last-event"),
            format!("{}\n", NOW - 1801),
        )
        .unwrap();
        let mut rig = Rig::with(dir, |_| ());
        rig.world.borrow_mut().gpu = Some(Err("journalctl exited".to_string()));
        for tick in 0..3 {
            rig.tick(NOW + tick);
        }
        let log = rig.log();
        assert_eq!(
            log.iter()
                .filter(|l| l.starts_with("warning: GPU reset journal reader unavailable"))
                .count(),
            1
        );
        assert!(!log.iter().any(|l| l.contains("clients blocked")));
        assert!(log.contains(&"clients allowed: override".to_string()));
    }
    #[test]
    fn each_separate_outage_of_the_kernel_log_warns_again() {
        let mut rig = Rig::new();
        for (tick, up) in [true, false, false, true, false, true]
            .into_iter()
            .enumerate()
        {
            rig.world.borrow_mut().gpu = Some(if up {
                Ok(None)
            } else {
                Err("gone".to_string())
            });
            rig.tick(NOW + tick as u64);
        }
        let warnings = rig
            .log()
            .iter()
            .filter(|l| l.contains("journal reader unavailable"))
            .count();
        assert_eq!(warnings, 2);
    }

    #[test]
    fn unreadable_memory_and_an_unreadable_session_both_block() {
        let mut rig = Rig::new();
        rig.world.borrow_mut().session =
            Some(Err("org.freedesktop.login1 is not there".to_string()));
        rig.tick(NOW);
        rig.tick(NOW + 1);
        assert_eq!(
            rig.log(),
            [
                "warning: can't read the session state: org.freedesktop.login1 is not there",
                "clients blocked: unable to read session state"
            ]
        );
        rig.world.borrow_mut().memory_mib = None;
        rig.tick(NOW + 2);
        assert_eq!(
            rig.state(),
            format!("blocked {NOW} unable to read available memory\n")
        );
    }

    #[test]
    fn a_memory_block_holds_across_ticks_until_the_floor_plus_the_margin() {
        let mut rig = Rig::new();
        rig.world.borrow_mut().memory_mib = Some(8000);
        rig.tick(NOW);
        rig.world.borrow_mut().memory_mib = Some(10_000);
        rig.tick(NOW + 1);
        assert_eq!(
            rig.state(),
            format!("blocked {NOW} available memory below 8192 MiB\n")
        );
        rig.world.borrow_mut().memory_mib = Some(10_241);
        rig.tick(NOW + 2);
        rig.world.borrow_mut().memory_mib = Some(10_000);
        rig.tick(NOW + 3);
        assert_eq!(
            rig.state(),
            format!("allowed {} no graphical session\n", NOW + 2)
        );
    }

    #[test]
    fn the_desk_users_agent_makes_an_unlocked_session_idle() {
        let mut rig = Rig::new();
        rig.in_use();
        rig.tick(NOW);
        let agent = Peer {
            uid: DESK,
            connection: 7,
        };
        assert!(
            rig.control
                .handle(&Request::Idle { idle: true }, agent, NOW, &|| ())
                .ok
        );
        rig.tick(NOW + 1);
        assert_eq!(
            rig.state(),
            format!("allowed {} idle for 10+ min\n", NOW + 1)
        );
        // The agent goes away: the session counts as in use again.
        rig.control.disconnected(7);
        rig.tick(NOW + 2);
        assert_eq!(
            rig.state(),
            format!("blocked {} session 2 in use\n", NOW + 2)
        );
    }

    #[test]
    fn since_moves_only_when_the_verdict_changes_not_the_reason() {
        let mut rig = Rig::new();
        rig.tick(NOW);
        rig.world.borrow_mut().session = Some(Ok(Some(DeskSession {
            id: "2".to_string(),
            uid: DESK,
            locked: true,
            foreground: true,
        })));
        rig.tick(NOW + 30);
        assert_eq!(rig.state(), format!("allowed {NOW} session locked\n"));
        assert_eq!(rig.log().len(), 2);
    }

    #[test]
    fn while_open_the_gate_is_renewed_on_every_tick() {
        let mut rig = Rig::new();
        rig.daemon.start().unwrap();
        for tick in 0..3 {
            rig.tick(NOW + tick * 15);
        }
        assert_eq!(rig.calls(), ["load", "open", "open", "open"]);
    }

    #[test]
    fn a_block_counts_the_drain_down_then_cuts_and_checks_for_leaks_once() {
        let mut rig = Rig::new();
        rig.tick(NOW);
        rig.calls();
        rig.in_use();
        rig.world.borrow_mut().connections = 2;
        for elapsed in [0, 15, 100, 119, 120, 135, 150] {
            rig.tick(NOW + 60 + elapsed);
        }
        assert_eq!(
            rig.calls(),
            [
                "close 120",
                "close 105",
                "close 20",
                "close 1",
                "close 0",
                "close 0",
                "close 0"
            ]
        );
        let warning = "warning: clients blocked but have 2 connection(s) open to the gated ports";
        assert_eq!(
            rig.log().iter().filter(|l| l.as_str() == warning).count(),
            1
        );
        // Gone, then back: that is a new occurrence.
        rig.world.borrow_mut().connections = 0;
        rig.tick(NOW + 300);
        rig.world.borrow_mut().connections = 2;
        rig.tick(NOW + 315);
        assert_eq!(
            rig.log().iter().filter(|l| l.as_str() == warning).count(),
            2
        );
    }

    #[test]
    fn stopping_mid_drain_leaves_only_the_time_that_was_left() {
        let mut rig = Rig::new();
        rig.in_use();
        rig.tick(NOW);
        rig.calls();
        rig.daemon.stop(NOW + 100);
        assert_eq!(rig.calls(), ["close 20"]);
    }

    #[test]
    fn a_table_removed_from_under_the_daemon_is_reloaded_blocked_at_once() {
        let mut rig = Rig::new();
        rig.daemon.start().unwrap();
        rig.tick(NOW);
        rig.calls();
        rig.world.borrow_mut().fail_updates = 1;
        rig.tick(NOW + 15);
        assert_eq!(rig.calls(), ["open", "load", "open"]);
        assert!(rig.log().last().unwrap().contains("reloading it blocked"));

        // The same while blocked: the reload starts blocked, then the close
        // puts the drain time right.
        rig.in_use();
        rig.tick(NOW + 30);
        rig.calls();
        rig.world.borrow_mut().fail_updates = 1;
        rig.tick(NOW + 45);
        assert_eq!(rig.calls(), ["close 105", "load", "close 105"]);
    }

    #[test]
    fn when_the_table_cannot_be_reloaded_the_daemon_gives_up() {
        let mut rig = Rig::new();
        rig.world.borrow_mut().fail_updates = 1;
        rig.world.borrow_mut().fail_load = true;
        let error = rig.daemon.tick(NOW).unwrap_err();
        assert!(error.0.contains("could not be reloaded"), "{error}");
        assert!(rig.daemon.start().is_err());
    }

    #[test]
    fn the_heartbeat_repeats_a_steady_verdict() {
        let mut rig = Rig::with(RunDir::new(), |settings| settings.heartbeat_seconds = 3600);
        rig.in_use();
        rig.world.borrow_mut().connections = 1;
        rig.tick(NOW);
        rig.tick(NOW + 3599);
        assert_eq!(rig.log().len(), 2, "{:?}", rig.log()); // the block, and the leak warning
        rig.tick(NOW + 3600);
        assert_eq!(
            rig.log().last().unwrap(),
            "clients still blocked since Mon 09:12: session 2 in use; 1 connection(s) open"
        );
        rig.tick(NOW + 3615);
        assert_eq!(rig.log().len(), 3);
    }

    #[test]
    fn tidy_removes_what_an_interrupted_write_left_and_nothing_else() {
        let run = RunDir::new();
        for name in [
            "override.tmp",
            "gpu-reset-last-event.tmp",
            "state.tmp",
            "state",
            "override",
            "notes",
        ] {
            std::fs::write(run.0.join(name), "x\n").unwrap();
        }
        let mut said = Vec::new();
        tidy(&run.0, &mut |line| said.push(line.to_string()));
        let mut left: Vec<String> = std::fs::read_dir(&run.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["notes", "override", "state"]);
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(said.iter().all(|line| line.starts_with("removed ")));
        // Nothing to do the second time, and nothing said.
        said.clear();
        tidy(&run.0, &mut |line| said.push(line.to_string()));
        assert!(said.is_empty(), "{said:?}");
    }

    /// A rig that works to a store: `desk-gate.toml` gates 192.0.2.10.
    fn rig_with_store() -> Rig {
        let dir = RunDir::new();
        let store = crate::settings::tests::store(&dir, "sources = [\"192.0.2.10\"]\n");
        let mut rig = Rig::with(dir, |_| ());
        rig.daemon = rig.daemon.with_store(store);
        rig
    }

    fn ask(rig: &mut Rig, request: &Request, now: u64) -> crate::protocol::Response {
        let root = Peer {
            uid: 0,
            connection: 3,
        };
        let control = Arc::clone(&rig.control);
        let daemon = RefCell::new(&mut rig.daemon);
        control.handle(request, root, now, &|| {
            daemon.borrow_mut().tick(now).unwrap();
        })
    }

    fn add(value: &str) -> Request {
        Request::Add {
            list: crate::protocol::List::Sources,
            value: value.to_string(),
        }
    }

    #[test]
    fn a_change_is_answered_once_the_status_shows_it() {
        let mut rig = rig_with_store();
        rig.in_use();
        rig.tick(NOW);
        let root = Peer {
            uid: 0,
            connection: 3,
        };
        let control = Arc::clone(&rig.control);
        let daemon = RefCell::new(&mut rig.daemon);
        let response = control.handle(&add("192.0.2.20"), root, NOW + 1, &|| {
            let mut daemon = daemon.borrow_mut();
            daemon.pass(NOW + 1).unwrap();
            // The pass is over, so `status` names the client, and nobody has
            // been answered before that.
            assert_eq!(daemon.answers.len(), 1);
            daemon.tick(NOW + 1).unwrap();
            assert!(daemon.answers.is_empty());
        });
        assert!(response.ok, "{response:?}");
    }

    #[test]
    fn a_client_added_while_blocked_gets_the_drain_time_from_then() {
        let mut rig = rig_with_store();
        rig.in_use();
        rig.tick(NOW);
        rig.tick(NOW + 500);
        assert_eq!(rig.calls(), ["close 120", "close 0"]);
        let response = ask(&mut rig, &add("192.0.2.20"), NOW + 501);
        assert!(response.ok, "{response:?}");
        rig.tick(NOW + 511);
        assert_eq!(
            rig.calls(),
            [
                "gate [192.0.2.10, 192.0.2.20] [11434]",
                "load",
                "close 120",
                "close 110"
            ]
        );
        // The verdict did not change with it.
        assert_eq!(rig.state(), format!("blocked {NOW} session 2 in use\n"));
        let status = ask(&mut rig, &Request::Status, NOW + 511).status.unwrap();
        assert_eq!(status.clients, "192.0.2.10 192.0.2.20");
        assert!(
            rig.log().contains(
                &"settings changed by uid 0: \"192.0.2.20\" added to sources".to_string()
            )
        );
    }

    #[test]
    fn a_client_added_while_open_leaves_the_gate_open() {
        let mut rig = rig_with_store();
        rig.tick(NOW);
        rig.calls();
        assert!(ask(&mut rig, &add("192.0.2.20"), NOW + 1).ok);
        assert_eq!(
            rig.calls(),
            ["gate [192.0.2.10, 192.0.2.20] [11434]", "load", "open"]
        );
    }

    #[test]
    fn a_gate_that_cannot_be_kept_is_put_back() {
        let mut rig = rig_with_store();
        rig.tick(NOW);
        rig.calls();
        // Where the file is written first, something is in the way.
        std::fs::create_dir(rig.dir.0.join("desk-gate.toml.tmp")).unwrap();
        let response = ask(&mut rig, &add("192.0.2.20"), NOW + 1);
        assert!(response.error.unwrap().contains("nothing was changed"));
        assert_eq!(
            rig.calls(),
            [
                "gate [192.0.2.10, 192.0.2.20] [11434]",
                "load",
                "gate [192.0.2.10] [11434]",
                "load",
                "open"
            ]
        );
        let settings = ask(&mut rig, &Request::Settings, NOW + 2).settings.unwrap();
        assert_eq!(settings.sources.len(), 1);
    }

    #[test]
    fn a_firewall_that_takes_neither_gate_stops_the_daemon() {
        let mut rig = rig_with_store();
        rig.tick(NOW);
        rig.world.borrow_mut().fail_load = true;
        let control = Arc::clone(&rig.control);
        let failed = std::cell::Cell::new(false);
        let daemon = RefCell::new(&mut rig.daemon);
        let root = Peer {
            uid: 0,
            connection: 3,
        };
        let response = control.handle(&add("192.0.2.20"), root, NOW + 1, &|| {
            failed.set(daemon.borrow_mut().tick(NOW + 1).is_err());
        });
        assert!(failed.get() && !response.ok);
        let file = std::fs::read_to_string(rig.dir.0.join("desk-gate.toml")).unwrap();
        assert!(!file.contains("192.0.2.20"));
    }

    #[test]
    fn a_number_is_in_force_at_once_and_leaves_the_firewall_alone() {
        let mut rig = rig_with_store();
        rig.tick(NOW);
        rig.calls();
        let floor = Request::Set {
            setting: crate::protocol::Number::MinMemAvailableMib,
            value: Some(40_000),
        };
        assert!(ask(&mut rig, &floor, NOW + 1).ok);
        assert!(rig.state().contains("available memory below 40000 MiB"));
        assert_eq!(rig.calls(), ["close 120"]);
    }

    /// Asks from another thread, as the socket does, and ticks when woken.
    fn refusals(rig: &mut Rig, now: u64) -> Response {
        let (wake, woken) = std::sync::mpsc::channel();
        let control = Arc::clone(&rig.control);
        let stranger = Peer {
            uid: 4242,
            connection: 1,
        };
        let asking = std::thread::spawn(move || {
            control.handle(&Request::Refusals, stranger, now, &|| {
                wake.send(()).unwrap()
            })
        });
        // Not woken when a recent reading answers.
        if woken.recv().is_ok() {
            rig.tick(now);
        }
        asking.join().unwrap()
    }

    #[test]
    fn who_was_refused_is_read_when_someone_asks_and_not_every_time() {
        let mut rig = Rig::new();
        rig.in_use();
        rig.daemon.start().unwrap();
        rig.tick(NOW);
        assert!(!rig.calls().contains(&"refusals".to_string()));
        let refused = vec![Refused {
            client: Client::Uid(947),
            port: 11434,
            times: 3,
            last: NOW + 5,
        }];
        rig.world.borrow_mut().refusals = Ok(refused.clone());
        let said = refusals(&mut rig, NOW + 10).refusals.unwrap();
        assert_eq!((said.since, said.refused), (NOW, refused));
        // Asked again at once, the firewall is left alone.
        assert!(refusals(&mut rig, NOW + 10).ok);
        let read = rig.calls().iter().filter(|c| *c == "refusals").count();
        assert_eq!(read, 1);
    }

    #[test]
    fn refusals_count_from_the_last_load_and_no_more_than_a_day() {
        let mut rig = Rig::new();
        rig.in_use();
        rig.daemon.start().unwrap();
        rig.tick(NOW);
        // The table went, and was loaded again.
        rig.world.borrow_mut().fail_updates = 1;
        rig.tick(NOW + 50);
        let said = refusals(&mut rig, NOW + 60).refusals.unwrap();
        assert_eq!(said.since, NOW + 50);

        let mut rig = Rig::new();
        rig.in_use();
        rig.daemon.start().unwrap();
        rig.tick(NOW);
        let later = NOW + 3 * REMEMBERED;
        let said = refusals(&mut rig, later).refusals.unwrap();
        assert_eq!(said.since, later - REMEMBERED);
    }

    #[test]
    fn refusals_that_cannot_be_read_are_an_error_to_whoever_asked_alone() {
        let mut rig = Rig::new();
        rig.in_use();
        rig.world.borrow_mut().refusals = Err("nft: no".to_string());
        let said = refusals(&mut rig, NOW);
        assert_eq!(said.error.as_deref(), Some("nft: no"));
        assert!(rig.state().starts_with("blocked "));
    }
}
