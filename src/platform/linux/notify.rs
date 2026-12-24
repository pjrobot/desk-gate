//! Telling systemd how the daemon is doing: the `sd_notify` protocol, which
//! is one datagram to the Unix socket named in `NOTIFY_SOCKET`. It is written
//! out here because libsystemd is a C library, and the protocol is small.
//!
//! The unit is `Type=notify`, so systemd counts the daemon as started only
//! when it says `READY=1`. Units ordered after it (a GPU service with
//! `After=desk-gate.service`, anything that `Requires=` it) then start with
//! the table already loaded, which `Type=simple` could not promise.

use std::ffi::OsStr;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};

/// The table is loaded, the socket is listening and the first verdict is
/// out.
pub fn ready() -> std::io::Result<()> {
    notify("READY=1")
}

/// A stop was asked for; the gate is about to be shut.
pub fn stopping() -> std::io::Result<()> {
    notify("STOPPING=1")
}

/// Sends `state` to the service manager. Not started by one (no
/// `NOTIFY_SOCKET`): nothing to do, and no error.
fn notify(state: &str) -> std::io::Result<()> {
    match std::env::var_os("NOTIFY_SOCKET") {
        Some(socket) => send(&socket, state),
        None => Ok(()),
    }
}

fn send(socket: &OsStr, state: &str) -> std::io::Result<()> {
    let name = socket.as_bytes();
    let address = match name {
        // A leading `@` is an abstract socket: a name, not a file.
        [b'@', name @ ..] => SocketAddr::from_abstract_name(name)?,
        [b'/', ..] => SocketAddr::from_pathname(socket)?,
        _ => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "NOTIFY_SOCKET is neither a path nor an abstract name",
            ));
        }
    };
    let datagram = UnixDatagram::unbound()?;
    datagram.send_to_addr(state.as_bytes(), &address)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::tests::RunDir;
    use std::time::Duration;

    fn received(socket: &UnixDatagram) -> String {
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buffer = [0; 64];
        let length = socket.recv(&mut buffer).unwrap();
        String::from_utf8_lossy(&buffer[..length]).into_owned()
    }

    #[test]
    fn a_state_is_one_datagram_to_a_socket_file() {
        let dir = RunDir::new();
        let path = dir.0.join("notify");
        let manager = UnixDatagram::bind(&path).unwrap();
        send(path.as_os_str(), "READY=1").unwrap();
        assert_eq!(received(&manager), "READY=1");
        send(path.as_os_str(), "STOPPING=1").unwrap();
        assert_eq!(received(&manager), "STOPPING=1");
    }

    #[test]
    fn an_at_sign_names_an_abstract_socket() {
        let name = format!("desk-gate-test-notify-{}", std::process::id());
        let manager =
            UnixDatagram::bind_addr(&SocketAddr::from_abstract_name(name.as_bytes()).unwrap())
                .unwrap();
        send(OsStr::new(&format!("@{name}")), "READY=1").unwrap();
        assert_eq!(received(&manager), "READY=1");
    }

    #[test]
    fn a_socket_that_is_not_there_or_not_a_socket_name_is_an_error() {
        let dir = RunDir::new();
        assert!(send(dir.0.join("absent").as_os_str(), "READY=1").is_err());
        assert!(send(OsStr::new("relative/path"), "READY=1").is_err());
    }
}
