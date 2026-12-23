//! The Linux [`SessionProbe`]: systemd-logind, over the system D-Bus.
//!
//! Lock state is logind's `LockedHint`, which the screen locker sets, and
//! foreground is `Active`. Idle is deliberately not read here: logind's
//! `IdleHint` is not set by every desktop, so idle comes from the agent.
//!
//! zbus is async. There is no runtime in this program: each call is driven
//! to completion on the calling thread with `zbus::block_on`, and zbus runs
//! the connection on a thread of its own.

use std::collections::HashMap;
use std::future::poll_fn;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::time::Duration;

use zbus::export::futures_core::Stream;
use zbus::wire::{OwnedObjectPath, OwnedVariant};
use zbus::{Connection, MessageStream};

use crate::platform::{BackendError, Result, SessionProbe};
use crate::session::{DeskSession, LoginSession, pick};

const LOGIND: &str = "org.freedesktop.login1";

/// A reply that takes longer than this counts as no reply, and blocks.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

fn connect() -> zbus::Result<Connection> {
    zbus::block_on(
        zbus::connection::Builder::system()
            .method_timeout(CALL_TIMEOUT)
            .build(),
    )
}

pub struct Logind {
    connection: Option<Connection>,
}

impl Logind {
    pub fn new() -> Self {
        Self { connection: None }
    }

    /// Every login session logind knows.
    pub fn sessions(&mut self) -> Result<Vec<LoginSession>> {
        let connection = match &self.connection {
            Some(connection) => connection.clone(),
            None => {
                let connection = connect().map_err(|e| BackendError(format!("system bus: {e}")))?;
                self.connection = Some(connection.clone());
                connection
            }
        };
        zbus::block_on(list(&connection)).map_err(|e| {
            // Start again from a new connection next time.
            self.connection = None;
            BackendError(format!("logind: {e}"))
        })
    }
}

impl Default for Logind {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionProbe for Logind {
    fn desk(&mut self) -> Result<Option<DeskSession>> {
        Ok(pick(&self.sessions()?))
    }
}

async fn list(connection: &Connection) -> zbus::Result<Vec<LoginSession>> {
    let reply = connection
        .call_method(
            Some(LOGIND),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "ListSessions",
            &(),
        )
        .await?;
    // (session id, uid, user name, seat, object path)
    let listed: Vec<(String, u32, String, String, OwnedObjectPath)> = reply.body().deserialize()?;
    let mut sessions = Vec::with_capacity(listed.len());
    for (id, uid, _user, _seat, path) in listed {
        let reply = connection
            .call_method(
                Some(LOGIND),
                &path,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &("org.freedesktop.login1.Session",),
            )
            .await;
        let reply = match reply {
            Ok(reply) => reply,
            // It ended between the two calls: there is nothing to read. Any
            // other failure is an error, because skipping a session that is
            // there could read an occupied desk as empty.
            Err(zbus::Error::FDO(e)) if matches!(*e, zbus::fdo::Error::UnknownObject(_)) => {
                continue;
            }
            Err(zbus::Error::MethodError(name, _, _))
                if name.as_str().ends_with(".NoSuchSession") =>
            {
                continue;
            }
            Err(e) => return Err(e),
        };
        let properties: HashMap<String, OwnedVariant> = reply.body().deserialize()?;
        sessions.push(LoginSession {
            id,
            uid,
            class: property(&properties, "Class")?,
            kind: property(&properties, "Type")?,
            remote: property(&properties, "Remote")?,
            state: property(&properties, "State")?,
            active: property(&properties, "Active")?,
            locked: property(&properties, "LockedHint")?,
        });
    }
    Ok(sessions)
}

/// A property that is missing or of another type is an error, not a default:
/// the decision must not rest on a guess.
fn property<'a, T>(properties: &'a HashMap<String, OwnedVariant>, name: &str) -> zbus::Result<T>
where
    T: TryFrom<&'a zbus::wire::Variant<'a>>,
{
    properties
        .get(name)
        .and_then(|value| T::try_from(value).ok())
        .ok_or_else(|| {
            zbus::Error::Failure(format!(
                "session property {name} is missing or of an unexpected type"
            ))
        })
}

/// Calls `changed` whenever logind signals anything (a lock, an unlock, a
/// session starting, ending or changing seat), so the daemon re-reads at once
/// and doesn't wait for its next poll. Returns only on error; the poll is the
/// fallback while this is down.
///
/// A lock or an unlock arrives as `PropertiesChanged` on the session's
/// object, with `LockedHint` in it. The rule takes every signal logind sends
/// and not that one alone: the daemon re-reads everything on any of them, and
/// a narrower rule would be one more thing to get wrong.
pub fn watch(changed: &dyn Fn()) -> Result<()> {
    let connection = connect().map_err(|e| BackendError(format!("system bus: {e}")))?;
    watch_on(&connection, changed)
}

fn watch_on(connection: &Connection, changed: &dyn Fn()) -> Result<()> {
    let rule = format!("type='signal',sender='{LOGIND}'");
    zbus::block_on(async {
        let mut stream =
            MessageStream::for_match_rule(rule.as_str(), connection, NonZeroUsize::new(64)).await?;
        while let Some(message) = poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await {
            message?;
            changed();
        }
        Ok::<(), zbus::Error>(())
    })
    .map_err(|e| BackendError(format!("logind signals: {e}")))?;
    Err(BackendError::new(
        "logind signals: the bus connection closed",
    ))
}

#[cfg(test)]
mod tests {
    //! The watcher against a real message bus: a private `dbus-daemon`, with
    //! a stand-in that owns logind's name and sends what logind sends when a
    //! session is locked. Skipped where `dbus-daemon` is not installed.

    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;
    use zbus::wire::Variant;

    struct Bus {
        daemon: Child,
        address: String,
    }

    impl Bus {
        fn start() -> Option<Self> {
            let mut daemon = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let mut address = String::new();
            BufReader::new(daemon.stdout.take()?)
                .read_line(&mut address)
                .ok()?;
            Some(Self {
                daemon,
                address: address.trim().to_string(),
            })
        }

        fn connect(&self) -> Connection {
            zbus::block_on(zbus::connection::Builder::address(self.address.as_str()).build())
                .unwrap()
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    /// What logind sends when a session's `LockedHint` changes.
    fn lock_signal(from: &Connection, locked: bool) {
        let changed = HashMap::from([("LockedHint", Variant::from(locked))]);
        zbus::block_on(from.emit_signal(
            None::<&str>,
            "/org/freedesktop/login1/session/_32",
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(
                "org.freedesktop.login1.Session",
                changed,
                Vec::<&str>::new(),
            ),
        ))
        .unwrap();
    }

    #[test]
    fn a_lock_signal_from_logind_wakes_the_watcher_and_other_senders_do_not() {
        let Some(bus) = Bus::start() else {
            crate::skipped(
                "a_lock_signal_from_logind_wakes_the_watcher_and_other_senders_do_not",
                "dbus-daemon is not installed",
            );
            return;
        };
        let woken = Arc::new(AtomicUsize::new(0));
        let watcher = bus.connect();
        std::thread::spawn({
            let woken = Arc::clone(&woken);
            move || {
                let _ = watch_on(&watcher, &|| {
                    woken.fetch_add(1, Ordering::SeqCst);
                });
            }
        });

        let logind = bus.connect();
        zbus::block_on(logind.request_name(LOGIND)).unwrap();
        // The watcher's rule takes a moment to reach the bus: send until one
        // signal gets through, which also bounds how long a wake may take.
        let started = Instant::now();
        while woken.load(Ordering::SeqCst) == 0 {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "no wake from a LockedHint change"
            );
            lock_signal(&logind, true);
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(200));

        // From here every signal is delivered: an unlock is exactly one wake.
        let before = woken.load(Ordering::SeqCst);
        lock_signal(&logind, false);
        let sent = Instant::now();
        while woken.load(Ordering::SeqCst) == before {
            assert!(sent.elapsed() < Duration::from_secs(5), "no wake on unlock");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(woken.load(Ordering::SeqCst), before + 1);

        // The same signal from anyone who is not logind wakes nothing.
        let stranger = bus.connect();
        lock_signal(&stranger, true);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(woken.load(Ordering::SeqCst), before + 1);
    }
}
