//! The daemon's socket: one thread per connection, one JSON request per
//! line, answered by [`Control::handle`].
//!
//! Anyone on the machine may connect (the socket is mode 0666); what a peer
//! may do is decided from its uid, which the kernel reports.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::clock;
use crate::control::{Control, Peer};
use crate::platform::linux::peer_uid;
use crate::protocol::{MAX_LINE, Request, Response};

/// A connection that says nothing for this long is closed. An agent repeats
/// itself several times within it.
const QUIET: Duration = Duration::from_secs(60);

/// Connections one user may hold at once, so a gated user cannot crowd out
/// the desk's agent or the CLI.
const PER_USER: usize = 8;

pub fn socket_path(run: &Path) -> PathBuf {
    run.join("desk-gate.sock")
}

/// Binds the socket in `run`, replacing one left by a previous daemon.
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

fn respond(mut stream: &UnixStream, response: &Response) -> std::io::Result<()> {
    let mut line = serde_json::to_string(response).map_err(std::io::Error::other)?;
    line.push('\n');
    stream.write_all(line.as_bytes())
}

fn converse(stream: &UnixStream, peer: Peer, control: &Control, wake: &(dyn Fn() + Send + Sync)) {
    if stream.set_read_timeout(Some(QUIET)).is_err()
        || stream.set_write_timeout(Some(QUIET)).is_err()
    {
        return;
    }
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        match (&mut reader).take(MAX_LINE).read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if !line.ends_with('\n') {
            // Cut off at the limit, or the peer went away mid-line.
            let _ = respond(stream, &Response::error("request too long or incomplete"));
            return;
        }
        let response = match serde_json::from_str::<Request>(&line) {
            Ok(request) => control.handle(&request, peer, clock::now(), &|| wake()),
            Err(e) => Response::error(format!("not a request: {e}")),
        };
        if respond(stream, &response).is_err() {
            return;
        }
    }
}

/// The client's side: one connection to the daemon.
pub struct Client {
    reader: BufReader<UnixStream>,
}

impl Client {
    pub fn connect(run: &Path) -> std::io::Result<Self> {
        let stream = UnixStream::connect(socket_path(run))?;
        // Longer than the daemon takes to act on an override, shorter than a
        // person waits.
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        Ok(Self {
            reader: BufReader::new(stream),
        })
    }

    pub fn ask(&mut self, request: &Request) -> std::io::Result<Response> {
        let mut line = serde_json::to_string(request).map_err(std::io::Error::other)?;
        line.push('\n');
        self.reader.get_mut().write_all(line.as_bytes())?;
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
