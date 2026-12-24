//! The connection to the daemon: one request line out, one answer line back.
//!
//! This module is the only place that knows how the daemon is reached. On
//! Linux and macOS that is its Unix socket. On Windows it is the daemon's
//! named pipe, through the daemon crate's own client end of it.
//! Nothing in a request says who is asking: the daemon reads that from the
//! socket or the pipe itself, and decides from it what this user may do.

use std::path::PathBuf;

use desk_gate::protocol::{Request, Response};

/// Why the daemon gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// Nothing is listening: no socket, or one left behind by a daemon that
    /// has gone.
    NotRunning,
    /// The socket is there, and this user may not open it.
    NotPermitted,
    /// Anything else, in the system's words.
    Failed(String),
}

/// Where the daemon listens. `DESK_GATE_RUN` moves it, as it does for the
/// CLI: it is there for tests.
pub fn endpoint() -> PathBuf {
    #[cfg(not(windows))]
    let default = || PathBuf::from("/run/desk-gate");
    #[cfg(windows)]
    let default = desk_gate::platform::windows::default_run_dir;
    let run = std::env::var_os("DESK_GATE_RUN").map_or_else(default, PathBuf::from);
    socket_in(&run)
}

#[cfg(any(target_os = "linux", windows))]
fn socket_in(run: &std::path::Path) -> PathBuf {
    desk_gate::server::socket_path(run)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn socket_in(run: &std::path::Path) -> PathBuf {
    run.join("desk-gate.sock")
}

#[cfg(unix)]
mod imp {
    use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::time::Duration;

    use desk_gate::protocol::{MAX_LINE, Request, Response};

    use super::TransportError;

    /// Longer than the daemon takes to act on an override (it answers within
    /// a few seconds), shorter than a person waits.
    const TIMEOUT: Duration = Duration::from_secs(10);

    fn classify(e: &std::io::Error) -> TransportError {
        match e.kind() {
            ErrorKind::NotFound | ErrorKind::ConnectionRefused => TransportError::NotRunning,
            ErrorKind::PermissionDenied => TransportError::NotPermitted,
            _ => TransportError::Failed(e.to_string()),
        }
    }

    fn failed(e: impl std::fmt::Display) -> TransportError {
        TransportError::Failed(e.to_string())
    }

    pub fn ask(endpoint: &Path, request: &Request) -> Result<Response, TransportError> {
        let mut stream = UnixStream::connect(endpoint).map_err(|e| classify(&e))?;
        stream.set_read_timeout(Some(TIMEOUT)).map_err(failed)?;
        stream.set_write_timeout(Some(TIMEOUT)).map_err(failed)?;
        let mut line = serde_json::to_string(request).map_err(failed)?;
        line.push('\n');
        stream.write_all(line.as_bytes()).map_err(failed)?;
        let mut answer = String::new();
        let read = BufReader::new(stream)
            .take(MAX_LINE * 4)
            .read_line(&mut answer)
            .map_err(|e| match e.kind() {
                ErrorKind::WouldBlock | ErrorKind::TimedOut => {
                    failed("the daemon did not answer in time")
                }
                _ => failed(e),
            })?;
        if read == 0 {
            return Err(failed("the daemon closed the connection without answering"));
        }
        serde_json::from_str(&answer)
            .map_err(|e| failed(format!("the daemon's answer could not be read: {e}")))
    }
}

#[cfg(windows)]
mod imp {
    use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
    use std::path::Path;
    use std::time::Duration;

    use desk_gate::platform::windows::pipe::PipeStream;
    use desk_gate::protocol::{MAX_LINE, Request, Response};

    use super::TransportError;

    /// Longer than the daemon takes to act on an override (it answers within
    /// a few seconds), shorter than a person waits.
    const TIMEOUT: Duration = Duration::from_secs(10);

    fn classify(e: &std::io::Error) -> TransportError {
        match e.kind() {
            // No pipe of that name: no daemon has made it.
            ErrorKind::NotFound => TransportError::NotRunning,
            ErrorKind::PermissionDenied => TransportError::NotPermitted,
            _ => TransportError::Failed(e.to_string()),
        }
    }

    fn failed(e: impl std::fmt::Display) -> TransportError {
        TransportError::Failed(e.to_string())
    }

    pub fn ask(endpoint: &Path, request: &Request) -> Result<Response, TransportError> {
        let stream = PipeStream::connect(&endpoint.to_string_lossy()).map_err(|e| classify(&e))?;
        stream.set_timeout(Some(TIMEOUT));
        let mut line = serde_json::to_string(request).map_err(failed)?;
        line.push('\n');
        (&stream).write_all(line.as_bytes()).map_err(failed)?;
        let mut answer = String::new();
        let read = BufReader::new(&stream)
            .take(MAX_LINE * 4)
            .read_line(&mut answer)
            .map_err(|e| match e.kind() {
                ErrorKind::TimedOut => failed("the daemon did not answer in time"),
                _ => failed(e),
            })?;
        if read == 0 {
            return Err(failed("the daemon closed the connection without answering"));
        }
        serde_json::from_str(&answer)
            .map_err(|e| failed(format!("the daemon's answer could not be read: {e}")))
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use std::path::Path;

    use desk_gate::protocol::{Request, Response};

    use super::TransportError;

    pub fn ask(_endpoint: &Path, _request: &Request) -> Result<Response, TransportError> {
        Err(TransportError::Failed(
            "the desk-gate daemon is not available on this operating system yet".to_string(),
        ))
    }
}

/// Asks the daemon at `endpoint` one thing, on a connection of its own.
pub fn ask(endpoint: &std::path::Path, request: &Request) -> Result<Response, TransportError> {
    imp::ask(endpoint, request)
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use desk_gate::decide::Mode;

    use super::*;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    /// A private directory for a socket, removed when dropped.
    pub(crate) struct RunDir(pub PathBuf);

    impl RunDir {
        pub(crate) fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "desk-gate-tray-test-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        pub(crate) fn socket(&self) -> PathBuf {
            self.0.join("desk-gate.sock")
        }
    }

    impl Drop for RunDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A stand-in daemon: answers each connection's one request with what
    /// `answer` makes of the line it read, `connections` times.
    pub(crate) fn serve(
        socket: &Path,
        connections: usize,
        answer: impl Fn(&str) -> String + Send + 'static,
    ) -> std::thread::JoinHandle<()> {
        let listener = UnixListener::bind(socket).unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(connections) {
                let mut stream = stream.unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                stream.write_all(answer(&line).as_bytes()).unwrap();
            }
        })
    }

    #[test]
    fn a_request_is_one_line_and_so_is_the_answer() {
        let dir = RunDir::new();
        let daemon = serve(&dir.socket(), 1, |line| {
            assert_eq!(
                line,
                "{\"cmd\":\"override\",\"mode\":\"allow\",\"seconds\":1800}\n"
            );
            "{\"ok\":false,\"error\":\"a gated user may not override the gate\"}\n".to_string()
        });
        let response = ask(
            &dir.socket(),
            &Request::Override {
                mode: Mode::Allow,
                seconds: Some(1800),
            },
        )
        .unwrap();
        daemon.join().unwrap();
        assert!(!response.ok);
        assert_eq!(
            response.error.as_deref(),
            Some("a gated user may not override the gate")
        );
    }

    #[test]
    fn no_socket_means_the_daemon_is_not_running() {
        let dir = RunDir::new();
        assert_eq!(
            ask(&dir.socket(), &Request::Status),
            Err(TransportError::NotRunning)
        );
    }

    #[test]
    fn a_socket_nobody_listens_on_means_the_daemon_is_not_running() {
        let dir = RunDir::new();
        drop(UnixListener::bind(dir.socket()).unwrap());
        assert!(dir.socket().exists());
        assert_eq!(
            ask(&dir.socket(), &Request::Status),
            Err(TransportError::NotRunning)
        );
    }

    #[test]
    fn a_socket_this_user_may_not_open_is_not_permitted() {
        let dir = RunDir::new();
        let _listener = UnixListener::bind(dir.socket()).unwrap();
        std::fs::set_permissions(dir.socket(), std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root opens it regardless; there is nothing to check as root.
        if std::os::unix::net::UnixStream::connect(dir.socket()).is_ok() {
            return;
        }
        assert_eq!(
            ask(&dir.socket(), &Request::Status),
            Err(TransportError::NotPermitted)
        );
    }

    #[test]
    fn an_answer_that_is_not_a_response_is_a_failure_not_a_panic() {
        let dir = RunDir::new();
        let daemon = serve(&dir.socket(), 2, |line| {
            if line.contains("status") {
                "not json\n".to_string()
            } else {
                String::new()
            }
        });
        assert!(matches!(
            ask(&dir.socket(), &Request::Status),
            Err(TransportError::Failed(message)) if message.contains("could not be read")
        ));
        assert!(matches!(
            ask(&dir.socket(), &Request::Auto),
            Err(TransportError::Failed(message)) if message.contains("without answering")
        ));
        daemon.join().unwrap();
    }

    #[test]
    fn the_endpoint_is_the_daemons_socket() {
        assert!(endpoint().ends_with("desk-gate.sock"));
    }
}

/// The same conversation as the Unix tests', over a real pipe made by the
/// daemon crate's server end.
#[cfg(all(test, windows))]
mod windows_tests {
    use std::io::{BufRead, BufReader, Write};
    use std::path::PathBuf;

    use desk_gate::decide::Mode;
    use desk_gate::platform::windows::pipe::PipeListener;

    use super::*;

    fn pipe(name: &str) -> PathBuf {
        PathBuf::from(format!(
            r"\\.\pipe\desk-gate-tray-test-{}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn a_request_is_one_line_and_so_is_the_answer() {
        let pipe = pipe("line");
        let listener = PipeListener::bind(&pipe.to_string_lossy()).unwrap();
        let daemon = std::thread::spawn(move || {
            let stream = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            assert_eq!(
                line,
                "{\"cmd\":\"override\",\"mode\":\"allow\",\"seconds\":1800}\n"
            );
            (&stream)
                .write_all(b"{\"ok\":false,\"error\":\"a gated user may not override the gate\"}\n")
                .unwrap();
        });
        let response = ask(
            &pipe,
            &Request::Override {
                mode: Mode::Allow,
                seconds: Some(1800),
            },
        )
        .unwrap();
        daemon.join().unwrap();
        assert!(!response.ok);
        assert_eq!(
            response.error.as_deref(),
            Some("a gated user may not override the gate")
        );
    }

    #[test]
    fn no_pipe_means_the_daemon_is_not_running() {
        assert_eq!(
            ask(&pipe("nobody"), &Request::Status),
            Err(TransportError::NotRunning)
        );
    }

    #[test]
    fn an_answer_that_is_not_a_response_is_a_failure_not_a_panic() {
        let pipe = pipe("junk");
        let listener = PipeListener::bind(&pipe.to_string_lossy()).unwrap();
        let daemon = std::thread::spawn(move || {
            for answer in [&b"not json\n"[..], b""] {
                let stream = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                (&stream).write_all(answer).unwrap();
            }
        });
        assert!(matches!(
            ask(&pipe, &Request::Status),
            Err(TransportError::Failed(message)) if message.contains("could not be read")
        ));
        assert!(matches!(
            ask(&pipe, &Request::Auto),
            Err(TransportError::Failed(message)) if message.contains("without answering")
        ));
        daemon.join().unwrap();
    }

    #[test]
    fn the_endpoint_is_the_daemons_pipe() {
        assert!(
            endpoint()
                .to_string_lossy()
                .starts_with(r"\\.\pipe\desk-gate")
        );
    }
}
