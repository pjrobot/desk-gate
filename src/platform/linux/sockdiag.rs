//! The gated clients' TCP connections, listed and destroyed over netlink
//! (`NETLINK_SOCK_DIAG`). This is what `ss` and `ss -K` do; destroying needs
//! `CAP_NET_ADMIN` and a kernel built with `CONFIG_INET_DIAG_DESTROY`.

use std::io;
use std::net::IpAddr;

use netlink_packet_core::{
    NLM_F_ACK, NLM_F_DUMP, NLM_F_REQUEST, NetlinkHeader, NetlinkMessage, NetlinkPayload,
};
use netlink_packet_sock_diag::constants::{AF_INET, AF_INET6, IPPROTO_TCP};
use netlink_packet_sock_diag::inet::{ExtensionFlags, InetRequest, SocketId, StateFlags};
use netlink_packet_sock_diag::{SockDiagDestroy, SockDiagMessage};
use netlink_sys::{Socket, SocketAddr, protocols::NETLINK_SOCK_DIAG};

use crate::ruleset::Gate;

/// One end of a TCP connection on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub local_port: u16,
    pub remote_port: u16,
    pub remote: IpAddr,
    /// Who owns the socket.
    pub uid: u32,
}

/// Whether `connection` is one the gate is about: a gated address connected
/// to a gated port here, or a gated user connected to a gated port anywhere.
pub fn is_gated(connection: &Connection, gate: &Gate) -> bool {
    // A dual-stack listener sees an IPv4 client as ::ffff:a.b.c.d.
    let remote = match connection.remote {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 @ IpAddr::V4(_) => v4,
    };
    let from_gated_address = match remote {
        IpAddr::V4(ip) => gate.v4.contains(&ip),
        IpAddr::V6(ip) => gate.v6.contains(&ip),
    };
    (gate.ports.contains(&connection.local_port) && from_gated_address)
        || (gate.ports.contains(&connection.remote_port) && gate.uids.contains(&connection.uid))
}

fn connect() -> io::Result<Socket> {
    let mut socket = Socket::new(NETLINK_SOCK_DIAG)?;
    socket.bind_auto()?;
    socket.connect(&SocketAddr::new(0, 0))?;
    Ok(socket)
}

fn send<T>(socket: &Socket, flags: u16, payload: T) -> io::Result<()>
where
    T: netlink_packet_core::NetlinkSerializable,
    NetlinkPayload<T>: From<T>,
{
    let mut header = NetlinkHeader::default();
    header.flags = flags;
    let mut message = NetlinkMessage::new(header, NetlinkPayload::from(payload));
    message.finalize();
    let mut buffer = vec![0; message.buffer_len()];
    message.serialize(&mut buffer);
    socket.send(&buffer, 0)?;
    Ok(())
}

/// Reads replies until `done` says the exchange is over.
fn receive(
    socket: &Socket,
    mut each: impl FnMut(NetlinkPayload<SockDiagMessage>) -> io::Result<bool>,
) -> io::Result<()> {
    let mut buffer = vec![0u8; 65_536];
    loop {
        let size = socket.recv(&mut &mut buffer[..], 0)?;
        let mut offset = 0;
        while offset < size {
            let message = NetlinkMessage::<SockDiagMessage>::deserialize(&buffer[offset..size])
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            let length = message.header.length as usize;
            if each(message.payload)? {
                return Ok(());
            }
            if length == 0 {
                break;
            }
            offset += length;
        }
    }
}

/// The gated clients' open connections, as requests that name each socket.
pub fn gated(gate: &Gate) -> io::Result<Vec<InetRequest>> {
    let socket = connect()?;
    let mut found = Vec::new();
    for (family, socket_id) in [
        (AF_INET, SocketId::new_v4()),
        (AF_INET6, SocketId::new_v6()),
    ] {
        send(
            &socket,
            NLM_F_REQUEST | NLM_F_DUMP,
            SockDiagMessage::InetRequest(InetRequest {
                family,
                protocol: IPPROTO_TCP,
                extensions: ExtensionFlags::empty(),
                // Connected in at least one direction: a client that has
                // finished sending and waits for its answer counts.
                states: StateFlags::ESTABLISHED
                    | StateFlags::FIN_WAIT1
                    | StateFlags::FIN_WAIT2
                    | StateFlags::CLOSE_WAIT,
                socket_id,
            }),
        )?;
        receive(&socket, |payload| match payload {
            NetlinkPayload::InnerMessage(SockDiagMessage::InetResponse(response)) => {
                let header = &response.header;
                let connection = Connection {
                    local_port: header.socket_id.source_port,
                    remote_port: header.socket_id.destination_port,
                    remote: header.socket_id.destination_address,
                    uid: header.uid,
                };
                if is_gated(&connection, gate) {
                    found.push(InetRequest {
                        family: header.family,
                        protocol: IPPROTO_TCP,
                        extensions: ExtensionFlags::empty(),
                        states: StateFlags::empty(),
                        socket_id: header.socket_id.clone(),
                    });
                }
                Ok(false)
            }
            NetlinkPayload::Done(_) => Ok(true),
            NetlinkPayload::Error(error) => Err(error.to_io()),
            _ => Ok(false),
        })?;
    }
    Ok(found)
}

/// Destroys the gated clients' open connections: each end gets a reset.
/// Returns how many were destroyed.
pub fn destroy(gate: &Gate) -> io::Result<usize> {
    let sockets = gated(gate)?;
    if sockets.is_empty() {
        return Ok(0);
    }
    let socket = connect()?;
    let mut destroyed = 0;
    for request in sockets {
        send(
            &socket,
            NLM_F_REQUEST | NLM_F_ACK,
            SockDiagDestroy::new(SockDiagMessage::InetRequest(request)),
        )?;
        receive(&socket, |payload| match payload {
            NetlinkPayload::Error(error) => match error.code {
                None => {
                    destroyed += 1;
                    Ok(true)
                }
                // It closed by itself in the meantime.
                Some(_) if error.to_io().raw_os_error() == Some(2) => Ok(true),
                Some(_) => Err(error.to_io()),
            },
            _ => Ok(false),
        })?;
    }
    Ok(destroyed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> Gate {
        Gate {
            ports: vec![11434, 3003],
            v4: vec!["192.0.2.10".parse().unwrap()],
            v6: vec!["2001:db8::10".parse().unwrap()],
            uids: vec![947],
            open_ttl: 60,
            drain_seconds: 120,
        }
    }

    fn connection(local_port: u16, remote: &str, remote_port: u16, uid: u32) -> Connection {
        Connection {
            local_port,
            remote_port,
            remote: remote.parse().unwrap(),
            uid,
        }
    }

    #[test]
    fn a_gated_address_on_a_gated_port_is_gated() {
        assert!(is_gated(
            &connection(11434, "192.0.2.10", 50_000, 64_000),
            &gate()
        ));
        assert!(is_gated(
            &connection(3003, "2001:db8::10", 50_000, 64_000),
            &gate()
        ));
        assert!(is_gated(
            &connection(11434, "::ffff:192.0.2.10", 50_000, 64_000),
            &gate()
        ));
    }

    #[test]
    fn a_gated_users_connection_to_a_gated_port_is_gated() {
        assert!(is_gated(
            &connection(50_000, "127.0.0.1", 11434, 947),
            &gate()
        ));
        assert!(is_gated(&connection(50_000, "::1", 3003, 947), &gate()));
    }

    #[test]
    fn everything_else_is_left_alone() {
        // Another address, another port, the gated address as a server, the
        // gated user's other traffic, and the service's own end of a local
        // connection.
        assert!(!is_gated(
            &connection(11434, "192.0.2.11", 50_000, 64_000),
            &gate()
        ));
        assert!(!is_gated(&connection(22, "192.0.2.10", 50_000, 0), &gate()));
        assert!(!is_gated(
            &connection(50_000, "192.0.2.10", 11434, 1000),
            &gate()
        ));
        assert!(!is_gated(
            &connection(50_000, "198.51.100.7", 443, 947),
            &gate()
        ));
        assert!(!is_gated(
            &connection(11434, "127.0.0.1", 50_000, 64_000),
            &gate()
        ));
    }
}
