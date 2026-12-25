//! Idle inhibitors the idle sources do not know about.
//!
//! An application that wants the screen kept on (a film, a call) asks in one
//! of several ways, and an idle source sees at most one of them: KWin holds
//! back `ext-idle-notify-v1` for a Wayland inhibitor, but not for one taken
//! over D-Bus (`org.freedesktop.ScreenSaver`) or from logind
//! (`systemd-inhibit --what=idle`). So once a source says the desk is idle,
//! this asks the two places that know of the others.

use std::time::{Duration, Instant};

use zbus::Connection;
use zbus::wire::OwnedVariant;

use crate::platform::{IdleSource, Result};

/// How often to ask while the source says idle. Nothing is asked while the
/// desk is in use anyway.
const POLL: Duration = Duration::from_secs(5);

/// Short, because the agent notices the person's return on the same thread.
const CALL_TIMEOUT: Duration = Duration::from_secs(1);

/// An [`IdleSource`] that is not idle while an inhibitor is held, nor until
/// `threshold` after it was last seen held: the end of a film is not the
/// moment the person left.
pub struct Inhibitable<F> {
    source: Box<dyn IdleSource>,
    threshold: Duration,
    /// Whether an inhibitor is held now.
    held: F,
    poll: Duration,
    last_held: Option<Instant>,
    /// What the source last said.
    source_idle: bool,
    /// What this last said.
    idle: bool,
}

impl<F: FnMut() -> bool> Inhibitable<F> {
    pub fn new(source: Box<dyn IdleSource>, threshold: Duration, held: F) -> Self {
        Self {
            source,
            threshold,
            held,
            poll: POLL,
            last_held: None,
            source_idle: false,
            idle: false,
        }
    }

    fn inhibited(&mut self) -> bool {
        if (self.held)() {
            self.last_held = Some(Instant::now());
        }
        self.last_held
            .is_some_and(|held| held.elapsed() < self.threshold)
    }
}

impl<F: FnMut() -> bool> IdleSource for Inhibitable<F> {
    fn wait(&mut self, timeout: Duration) -> Result<bool> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = if self.source_idle {
                left.min(self.poll)
            } else {
                left
            };
            self.source_idle = self.source.wait(wait)?;
            let idle = self.source_idle && !self.inhibited();
            if idle != self.idle || Instant::now() >= deadline {
                self.idle = idle;
                return Ok(idle);
            }
        }
    }

    fn name(&self) -> &'static str {
        self.source.name()
    }
}

/// Asks Plasma and logind whether anything inhibits idle.
///
/// A bus or a service that does not answer counts as no inhibitor: most
/// desktops have no Plasma to ask, and must still be able to go idle.
pub struct Inhibitors {
    session: Option<Connection>,
    system: Option<Connection>,
}

impl Inhibitors {
    pub fn new() -> Self {
        let connect = |builder: zbus::connection::Builder<'static>| {
            zbus::block_on(builder.method_timeout(CALL_TIMEOUT).build()).ok()
        };
        Self {
            session: connect(zbus::connection::Builder::session()),
            system: connect(zbus::connection::Builder::system()),
        }
    }

    pub fn held(&self) -> bool {
        let plasma = |c| zbus::block_on(plasma_inhibited(c)).unwrap_or(false);
        let logind = |c| zbus::block_on(logind_inhibited(c)).unwrap_or(false);
        self.session.as_ref().is_some_and(plasma) || self.system.as_ref().is_some_and(logind)
    }
}

/// Plasma's `ChangeScreenSettings` policy: something wants the screen kept
/// on. An inhibitor of sleep alone (a download, a backup) does not set it,
/// and says nothing about anyone being at the desk.
const CHANGE_SCREEN_SETTINGS: u32 = 4;

async fn plasma_inhibited(connection: &Connection) -> zbus::Result<bool> {
    connection
        .call_method(
            Some("org.kde.Solid.PowerManagement.PolicyAgent"),
            "/org/kde/Solid/PowerManagement/PolicyAgent",
            Some("org.kde.Solid.PowerManagement.PolicyAgent"),
            "HasInhibition",
            &(CHANGE_SCREEN_SETTINGS,),
        )
        .await?
        .body()
        .deserialize()
}

async fn logind_inhibited(connection: &Connection) -> zbus::Result<bool> {
    let reply = connection
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.Manager", "BlockInhibited"),
        )
        .await?;
    let value: OwnedVariant = reply.body().deserialize()?;
    Ok(String::try_from(value).is_ok_and(|what| blocks_idle(&what)))
}

/// `BlockInhibited` is a colon-separated list, such as `sleep:idle`.
fn blocks_idle(what: &str) -> bool {
    what.split(':').any(|what| what == "idle")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    /// Says what the cell says, at once if it changed and otherwise at the
    /// timeout.
    struct Desk(Rc<Cell<bool>>, bool);

    impl IdleSource for Desk {
        fn wait(&mut self, timeout: Duration) -> Result<bool> {
            if self.0.get() == self.1 {
                std::thread::sleep(timeout);
            }
            self.1 = self.0.get();
            Ok(self.1)
        }

        fn name(&self) -> &'static str {
            "desk"
        }
    }

    const TICK: Duration = Duration::from_millis(5);
    const LONG: Duration = Duration::from_secs(30);

    fn source(
        threshold: Duration,
        idle: &Rc<Cell<bool>>,
        held: &Rc<Cell<bool>>,
    ) -> Inhibitable<impl FnMut() -> bool + use<>> {
        let held = held.clone();
        let desk = Box::new(Desk(idle.clone(), false));
        let mut source = Inhibitable::new(desk, threshold, move || held.get());
        source.poll = TICK;
        source
    }

    #[test]
    fn an_idle_desk_is_in_use_while_an_inhibitor_is_held() {
        let (idle, held) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(true)));
        let mut source = source(LONG, &idle, &held);
        assert!(!source.wait(TICK * 4).unwrap());
        // Released, but not for the threshold yet.
        held.set(false);
        assert!(!source.wait(TICK * 4).unwrap());
    }

    #[test]
    fn it_is_idle_a_threshold_after_the_inhibitor_is_released() {
        let (idle, held) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(true)));
        let threshold = Duration::from_millis(60);
        let mut source = source(threshold, &idle, &held);
        assert!(!source.wait(TICK).unwrap());
        held.set(false);
        let released = Instant::now();
        assert!(source.wait(LONG).unwrap());
        assert!(released.elapsed() >= threshold - TICK * 2);
        assert!(released.elapsed() < LONG / 2);
    }

    #[test]
    fn an_inhibitor_taken_while_idle_puts_the_desk_in_use() {
        let (idle, held) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(false)));
        let mut source = source(LONG, &idle, &held);
        assert!(source.wait(LONG).unwrap());
        held.set(true);
        let started = Instant::now();
        assert!(!source.wait(LONG).unwrap());
        assert!(started.elapsed() < LONG / 2);
    }

    #[test]
    fn nothing_is_asked_while_the_desk_is_in_use() {
        let idle = Rc::new(Cell::new(false));
        let desk = Box::new(Desk(idle, false));
        let mut source = Inhibitable::new(desk, LONG, || panic!("asked"));
        assert!(!source.wait(TICK).unwrap());
    }

    #[test]
    fn idle_is_found_among_what_logind_says_is_blocked() {
        assert!(blocks_idle("idle"));
        assert!(blocks_idle("sleep:idle:handle-lid-switch"));
        assert!(!blocks_idle("handle-power-key:handle-lid-switch"));
        assert!(!blocks_idle(""));
    }
}
