//! The daemon's socket: one thread per connection, one JSON request per
//! line, answered by [`Control::handle`].
//!
//! Anyone on the machine may connect (the socket is mode 0666); what a peer
//! may do is decided from its uid, which the kernel reports.
//!
//! On Windows the socket is a named pipe, and the rest is the same: anyone
//! logged in may connect, and who a peer is comes from the pipe, never from
//! what it sends.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(not(windows))]
use std::os::unix::fs::PermissionsExt;
#[cfg(not(windows))]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::clock;
use crate::control::{Control, Peer};
#[cfg(not(windows))]
use crate::platform::linux::peer_uid;
#[cfg(windows)]
use crate::platform::windows::pipe::{PipeListener, PipeStream};
use crate::protocol::{MAX_LINE, Request, Response};

/// What the daemon listens on, and one connection over it.
#[cfg(not(windows))]
pub type Listener = UnixListener;
#[cfg(not(windows))]
type Stream = UnixStream;
#[cfg(windows)]
pub type Listener = PipeListener;
#[cfg(windows)]
type Stream = PipeStream;

/// A connection that says nothing for this long is closed. An agent repeats
/// itself several times within it.
const QUIET: Duration = Duration::from_secs(60);

/// Connections one user may hold at once, so a gated user cannot crowd out
/// the desk's agent or the CLI.
const PER_USER: usize = 8;

/// A peer has this long to send its first request on Windows, where it
/// can't be told who it is, or counted against its user's share, until it
/// has.
#[cfg(windows)]
const FIRST_REQUEST: Duration = Duration::from_secs(5);

#[cfg(not(windows))]
pub fn socket_path(run: &Path) -> PathBuf {
    run.join("desk-gate.sock")
}

/// The pipe's name for the runtime directory `run`. Pipes live in a
/// namespace of their own, not in a directory: the installed daemon's is
/// `\\.\pipe\desk-gate`, and any other runtime directory (a test's) gets a
/// name of its own made from its path.
#[cfg(windows)]
pub fn socket_path(run: &Path) -> PathBuf {
    if run == crate::platform::windows::default_run_dir() {
        return PathBuf::from(r"\\.\pipe\desk-gate");
    }
    // FNV-1a over the path: the same directory always gives the same name.
    let hash = run
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    PathBuf::from(format!(r"\\.\pipe\desk-gate-{hash:016x}"))
}

/// Creates the pipe for `run`. Fails if a daemon already has it.
#[cfg(windows)]
pub fn bind(run: &Path) -> std::io::Result<Listener> {
    PipeListener::bind(&socket_path(run).to_string_lossy())
}

/// Binds the socket in `run`, replacing one left by a previous daemon.
#[cfg(not(windows))]
pub fn bind(run: &Path) -> std::io::Result<UnixListener> {
    let path = socket_path(run);
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666))?;
    Ok(listener)
}

/// Serves connections until the listener fails. `wake` asks the decision
/// loop to run now.
#[cfg(not(windows))]
pub fn serve(listener: &UnixListener, control: &Arc<Control>, wake: Arc<dyn Fn() + Send + Sync>) {
    let next_connection = AtomicU64::new(1);
    let open: Arc<Mutex<HashMap<u32, usize>>> = Arc::default();
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let Ok(uid) = peer_uid(&stream) else { continue };
        {
            let mut open = open.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let held = open.entry(uid).or_insert(0);
            if *held >= PER_USER {
                let _ = respond(&stream, &Response::error("too many connections"));
                continue;
            }
            *held += 1;
        }
        let peer = Peer {
            uid,
            administrator: uid == 0,
            connection: next_connection.fetch_add(1, Ordering::Relaxed),
        };
        let control = Arc::clone(control);
        let wake = Arc::clone(&wake);
        let held = Arc::clone(&open);
        let spawned = std::thread::Builder::new()
            .name("connection".to_string())
            .spawn(move || {
                converse(&stream, peer, &control, wake.as_ref());
                if control.disconnected(peer.connection) {
                    wake();
                }
                let mut held = held.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(held) = held.get_mut(&peer.uid) {
                    *held = held.saturating_sub(1);
                }
            });
        if spawned.is_err() {
            // Out of threads: the connection is dropped, and its count with it.
            let mut open = open.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(held) = open.get_mut(&uid) {
                *held = held.saturating_sub(1);
            }
        }
    }
}

/// Serves connections until the listener fails. `wake` asks the decision
/// loop to run now.
///
/// A pipe says who its client is only once the client has sent something,
/// so here the first request is read before the peer is known, and nothing
/// is answered until it is. A peer that sends nothing is dropped after
/// [`FIRST_REQUEST`]; the pipe itself limits how many can be waiting.
#[cfg(windows)]
pub fn serve(listener: &Listener, control: &Arc<Control>, wake: Arc<dyn Fn() + Send + Sync>) {
    let next_connection = Arc::new(AtomicU64::new(1));
    let open: Arc<Mutex<HashMap<u32, usize>>> = Arc::default();
    loop {
        let stream = match listener.accept() {
            Ok(stream) => stream,
            Err(_) => {
                // Out of handles, most likely: not so fast as to spin.
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        let control = Arc::clone(control);
        let wake = Arc::clone(&wake);
        let held = Arc::clone(&open);
        let next_connection = Arc::clone(&next_connection);
        // If no thread can be started the connection is dropped with the
        // closure, which is all there is to undo.
        let _ = std::thread::Builder::new()
            .name("connection".to_string())
            .spawn(move || {
                stream.set_timeout(Some(FIRST_REQUEST));
                let mut reader = BufReader::new(&stream);
                let Some(first) = read_request(&mut reader) else {
                    return;
                };
                let Ok(who) = stream.peer() else {
                    return;
                };
                {
                    let mut held = held.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    let held = held.entry(who.number).or_insert(0);
                    if *held >= PER_USER {
                        let _ = respond(&stream, &Response::error("too many connections"));
                        return;
                    }
                    *held += 1;
                }
                let connection = next_connection.fetch_add(1, Ordering::Relaxed);
                stream.set_timeout(Some(QUIET));
                let mut line = first;
                loop {
                    // Asked again for every request: an administrator is
                    // known by their own number while they are at the desk
                    // and as the administrator otherwise, and who is at the
                    // desk changes.
                    let peer = Peer {
                        uid: who.uid(),
                        administrator: who.administrator,
                        connection,
                    };
                    if !answer(&stream, &line, peer, &control, wake.as_ref()) {
                        break;
                    }
                    match read_request(&mut reader) {
                        Some(next) => line = next,
                        None => break,
                    }
                }
                if control.disconnected(connection) {
                    wake();
                }
                let mut held = held.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(held) = held.get_mut(&who.number) {
                    *held = held.saturating_sub(1);
                }
            });
    }
}

fn respond(mut stream: &Stream, response: &Response) -> std::io::Result<()> {
    let mut line = serde_json::to_string(response).map_err(std::io::Error::other)?;
    line.push('\n');
    stream.write_all(line.as_bytes())
}

/// The next line from a peer, or `None` when there will be no more: it
/// closed, it went quiet, or it failed.
fn read_request(reader: &mut BufReader<&Stream>) -> Option<String> {
    let mut line = String::new();
    match reader.take(MAX_LINE).read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line),
    }
}

/// Answers one line from `peer`. False when the conversation is over.
fn answer(
    stream: &Stream,
    line: &str,
    peer: Peer,
    control: &Control,
    wake: &(dyn Fn() + Send + Sync),
) -> bool {
    if !line.ends_with('\n') {
        // Cut off at the limit, or the peer went away mid-line.
        let _ = respond(stream, &Response::error("request too long or incomplete"));
        return false;
    }
    let response = match serde_json::from_str::<Request>(line) {
        Ok(request) => control.handle(&request, peer, clock::now(), &|| wake()),
        Err(e) => Response::error(format!("not a request: {e}")),
    };
    respond(stream, &response).is_ok()
}

#[cfg(not(windows))]
fn converse(stream: &UnixStream, peer: Peer, control: &Control, wake: &(dyn Fn() + Send + Sync)) {
    if stream.set_read_timeout(Some(QUIET)).is_err()
        || stream.set_write_timeout(Some(QUIET)).is_err()
    {
        return;
    }
    let mut reader = BufReader::new(stream);
    while let Some(line) = read_request(&mut reader) {
        if !answer(stream, &line, peer, control, wake) {
            return;
        }
    }
}

/// The client's side: one connection to the daemon.
pub struct Client {
    reader: BufReader<Stream>,
}

/// Longer than the daemon takes to act on an override, shorter than a person
/// waits.
const CLIENT_WAIT: Duration = Duration::from_secs(10);

/// The settings, with every list full, fit in this.
const MAX_ANSWER: u64 = 256 * 1024;

impl Client {
    #[cfg(not(windows))]
    pub fn connect(run: &Path) -> std::io::Result<Self> {
        let stream = UnixStream::connect(socket_path(run))?;
        stream.set_read_timeout(Some(CLIENT_WAIT))?;
        stream.set_write_timeout(Some(CLIENT_WAIT))?;
        Ok(Self {
            reader: BufReader::new(stream),
        })
    }

    #[cfg(windows)]
    pub fn connect(run: &Path) -> std::io::Result<Self> {
        let stream = PipeStream::connect(&socket_path(run).to_string_lossy())?;
        stream.set_timeout(Some(CLIENT_WAIT));
        Ok(Self {
            reader: BufReader::new(stream),
        })
    }

    pub fn ask(&mut self, request: &Request) -> std::io::Result<Response> {
        let mut line = serde_json::to_string(request).map_err(std::io::Error::other)?;
        line.push('\n');
        let mut stream: &Stream = self.reader.get_ref();
        stream.write_all(line.as_bytes())?;
        let mut answer = String::new();
        if (&mut self.reader).take(MAX_ANSWER).read_line(&mut answer)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        serde_json::from_str(&answer).map_err(std::io::Error::other)
    }
}

/// The rules for who may do what, tried over the real pipe by a peer that
/// is not an administrator. Everywhere else in the tests the peer is this
/// process, which on a CI runner is elevated.
#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use crate::control::tests::RunDir;
    use crate::control::{GATED, NOT_THE_DESK};
    use crate::decide::Mode;
    use crate::platform::windows::{identity, process};
    use crate::protocol::Status;

    const CHILD: &str = "server::windows_tests::child_asks_as_an_ordinary_user";

    fn status(reason: &str) -> Status {
        Status {
            verdict: "blocked".to_string(),
            since: 1_797_844_320,
            reason: reason.to_string(),
            clients: "192.0.2.10".to_string(),
            gpu_fault: None,
            desk: None,
            override_: None,
        }
    }

    /// A daemon's control and pipe with no decision loop behind it: every
    /// wake is answered at once with a tick that saw `desk` at the desk.
    fn serve_with(dir: &RunDir, desk: Option<u32>, gated: Vec<u32>) {
        let control = Arc::new(Control::new(dir.0.clone(), 600, gated));
        let tick = {
            let control = Arc::clone(&control);
            move || {
                let view = control.begin_tick(desk);
                let reason = match view.override_ {
                    Some(_) => "override",
                    None => "session 2 in use",
                };
                control.end_tick(view, status(reason));
            }
        };
        tick();
        let listener = bind(&dir.0).unwrap();
        std::thread::spawn(move || serve(&listener, &control, Arc::new(tick)));
    }

    /// Not a test of its own: the ordinary user's side of the tests below.
    /// What it must be told is in its environment.
    #[test]
    #[ignore = "run by the tests of what an ordinary user may do"]
    fn child_asks_as_an_ordinary_user() {
        let Some(run) = std::env::var_os("DESK_GATE_TEST_RUN") else {
            return;
        };
        let expected = std::env::var("DESK_GATE_TEST_EXPECT").unwrap();
        let who = identity::own_who().unwrap();
        assert!(!who.administrator, "the child is elevated");
        println!("child: asking as {who:?}, expecting {expected}");
        let mut client = Client::connect(Path::new(&run)).unwrap();
        // Anyone may ask for the status.
        let asked = client.ask(&Request::Status).unwrap();
        assert!(asked.ok, "{asked:?}");
        let overridden = client
            .ask(&Request::Override {
                mode: Mode::Allow,
                seconds: Some(60),
            })
            .unwrap();
        let idle = client.ask(&Request::Idle { idle: true }).unwrap();
        println!("child: override {overridden:?}, idle {idle:?}");
        match expected.as_str() {
            "desk" => {
                assert!(overridden.ok, "{overridden:?}");
                assert_eq!(overridden.status.unwrap().reason, "override");
                assert!(idle.ok, "{idle:?}");
            }
            "stranger" => {
                assert_eq!(overridden.error.as_deref(), Some(NOT_THE_DESK));
                assert!(!idle.ok, "{idle:?}");
            }
            "gated" => {
                assert_eq!(overridden.error.as_deref(), Some(GATED));
                assert!(!idle.ok, "{idle:?}");
            }
            other => panic!("no such expectation: {other}"),
        }
    }

    /// Runs the child against the daemon in `dir`, or says that it can't.
    fn as_an_ordinary_user(test: &str, dir: &RunDir, expected: &str) -> bool {
        if !identity::elevated().unwrap() {
            assert!(
                std::env::var_os("DESK_GATE_TEST_WFP").is_none_or(|v| v != "required"),
                "{test}: giving up an administrator's rights needs having them"
            );
            crate::skipped(
                test,
                "needs an elevated process to start an ordinary one from",
            );
            return false;
        }
        let code = process::run_test_as_an_ordinary_user(
            CHILD,
            &[
                ("DESK_GATE_TEST_RUN", &dir.0.to_string_lossy()),
                ("DESK_GATE_TEST_EXPECT", expected),
            ],
        )
        .unwrap();
        assert_eq!(code, 0, "the ordinary user's side failed: see its output");
        true
    }

    #[test]
    fn an_ordinary_user_at_the_desk_may_override_and_report_idle() {
        let dir = RunDir::new();
        let own = identity::own_who().unwrap().number;
        serve_with(&dir, Some(own), Vec::new());
        if !as_an_ordinary_user(
            "an_ordinary_user_at_the_desk_may_override_and_report_idle",
            &dir,
            "desk",
        ) {
            return;
        }
        assert!(std::fs::read_to_string(dir.0.join("override")).is_ok());
    }

    #[test]
    fn an_ordinary_user_who_is_not_at_the_desk_may_not_but_an_administrator_may() {
        let dir = RunDir::new();
        // Somebody else is at the desk.
        let other = identity::number("S-1-5-21-1004336348-1177238915-682003330-1999");
        serve_with(&dir, Some(other), Vec::new());
        if !as_an_ordinary_user(
            "an_ordinary_user_who_is_not_at_the_desk_may_not_but_an_administrator_may",
            &dir,
            "stranger",
        ) {
            return;
        }
        assert!(!dir.0.join("override").exists());
        // This process is the same account, elevated: it may, as root may.
        let mut client = Client::connect(&dir.0).unwrap();
        let overridden = client
            .ask(&Request::Override {
                mode: Mode::Block,
                seconds: None,
            })
            .unwrap();
        assert!(overridden.ok, "{overridden:?}");
        // And its idle reports are no more believed than root's are.
        let idle = client.ask(&Request::Idle { idle: true }).unwrap();
        assert!(!idle.ok, "{idle:?}");
    }

    #[test]
    fn a_gated_user_may_not_override_from_the_desk_either() {
        let dir = RunDir::new();
        let own = identity::own_who().unwrap().number;
        serve_with(&dir, Some(own), vec![own]);
        if !as_an_ordinary_user(
            "a_gated_user_may_not_override_from_the_desk_either",
            &dir,
            "gated",
        ) {
            return;
        }
        assert!(!dir.0.join("override").exists());
    }
}
