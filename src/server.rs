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
                let Ok(uid) = stream.peer() else {
                    return;
                };
                {
                    let mut held = held.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    let held = held.entry(uid).or_insert(0);
                    if *held >= PER_USER {
                        let _ = respond(&stream, &Response::error("too many connections"));
                        return;
                    }
                    *held += 1;
                }
                let peer = Peer {
                    uid,
                    connection: next_connection.fetch_add(1, Ordering::Relaxed),
                };
                stream.set_timeout(Some(QUIET));
                let mut line = first;
                while answer(&stream, &line, peer, &control, wake.as_ref()) {
                    match read_request(&mut reader) {
                        Some(next) => line = next,
                        None => break,
                    }
                }
                if control.disconnected(peer.connection) {
                    wake();
                }
                let mut held = held.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(held) = held.get_mut(&peer.uid) {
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
        if (&mut self.reader)
            .take(MAX_LINE * 4)
            .read_line(&mut answer)?
            == 0
        {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        serde_json::from_str(&answer).map_err(std::io::Error::other)
    }
}
