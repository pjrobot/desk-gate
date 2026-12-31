//! The TCP ports something is listening on and the connections open, from
//! `/proc/net/tcp` and `tcp6`, which anyone may read.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::platform::{Connection, Result};

/// The state column of a listening socket (`TCP_LISTEN`).
const LISTEN: &str = "0A";
/// And of an open connection (`TCP_ESTABLISHED`).
const ESTABLISHED: &str = "01";

/// The local ports of the listening sockets in the text of one table: a
/// heading, then rows of a number, `address:port` for this end and the far
/// one, and the state, all in hexadecimal. A row that can't be read is left
/// out.
fn listening(table: &str) -> impl Iterator<Item = u16> {
    table.lines().skip(1).filter_map(|row| {
        let mut fields = row.split_whitespace().skip(1);
        let local = fields.next()?;
        let state = fields.nth(1)?;
        let (_, port) = local.rsplit_once(':')?;
        (state == LISTEN)
            .then(|| u16::from_str_radix(port, 16).ok())
            .flatten()
    })
}

pub fn ports() -> Result<BTreeSet<u16>> {
    let mut ports: BTreeSet<u16> = listening(&std::fs::read_to_string("/proc/net/tcp")?).collect();
    // Not there with IPv6 off.
    if let Ok(table) = std::fs::read_to_string("/proc/net/tcp6") {
        ports.extend(listening(&table));
    }
    Ok(ports)
}

/// `address:port` as the tables have it: the address in 32-bit words as they
/// lie in memory, the port as a number.
fn end(text: &str) -> Option<SocketAddr> {
    let (address, port) = text.rsplit_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let mut bytes = Vec::new();
    for start in (0..address.len()).step_by(8) {
        let word = u32::from_str_radix(address.get(start..start + 8)?, 16).ok()?;
        bytes.extend(word.to_ne_bytes());
    }
    let ip = if bytes.len() == 4 {
        IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(bytes).ok()?))
    } else {
        IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?)).to_canonical()
    };
    Some(SocketAddr::new(ip, port))
}

/// The open connections in the text of one table.
fn established(table: &str) -> impl Iterator<Item = Connection> {
    table.lines().skip(1).filter_map(|row| {
        let mut fields = row.split_whitespace().skip(1);
        let (local, remote) = (fields.next()?, fields.next()?);
        (fields.next()? == ESTABLISHED).then_some(())?;
        Some(Connection {
            local: end(local)?,
            remote: end(remote)?,
            // Past the queues, the timer and the retransmits.
            uid: fields.nth(3)?.parse().ok(),
        })
    })
}

pub fn open_connections() -> Result<Vec<Connection>> {
    let mut open: Vec<_> = established(&std::fs::read_to_string("/proc/net/tcp")?).collect();
    if let Ok(table) = std::fs::read_to_string("/proc/net/tcp6") {
        open.extend(established(&table));
    }
    Ok(open)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Rows as the kernel writes them.
    #[test]
    fn only_listening_sockets_count_and_by_their_own_port() {
        let v4 = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:2CAA 00000000:0000 0A 00000000:00000000 00:00000000 00000000   971        0 20931 1 0000000000000000 100 0 0 10 0
   1: 0A0200C0:1F90 140200C0:C350 01 00000000:00000000 00:00000000 00000000  1000        0 20932 1 0000000000000000 100 0 0 10 0
   2: garbage
";
        assert_eq!(listening(v4).collect::<Vec<_>>(), [11434]);
        let v6 = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000000000000:1FFC 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 20933 1 0000000000000000 100 0 0 10 0
";
        assert_eq!(listening(v6).collect::<Vec<_>>(), [8188]);
        assert_eq!(listening("").count(), 0);
    }

    #[cfg(target_endian = "little")]
    #[test]
    fn open_connections_have_both_ends_and_whose_they_are() {
        let v4 = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:2CAA 00000000:0000 0A 00000000:00000000 00:00000000 00000000   971        0 20931 1
   1: 0A0200C0:1F90 140200C0:C350 01 00000000:00000000 00:00000000 00000000  1000        0 20932 1
";
        let v6 = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: B80D0120000000000000000001000000:2CAA B80D0120000000000000000020000000:C350 01 00000000:00000000 00:00000000 00000000   971        0 20933 1
   1: 0000000000000000FFFF00000A0200C0:2CAA 0000000000000000FFFF0000140200C0:C350 01 00000000:00000000 00:00000000 00000000   971        0 20934 1
";
        let read = |table| {
            established(table)
                .map(|c| format!("{} {} {:?}", c.local, c.remote, c.uid))
                .collect::<Vec<_>>()
        };
        assert_eq!(read(v4), ["192.0.2.10:8080 192.0.2.20:50000 Some(1000)"]);
        assert_eq!(
            read(v6),
            [
                "[2001:db8::1]:11434 [2001:db8::20]:50000 Some(971)",
                "192.0.2.10:11434 192.0.2.20:50000 Some(971)",
            ]
        );
    }

    #[test]
    fn a_real_connection_is_found_with_its_owner() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let expected = Connection {
            local: client.local_addr().unwrap(),
            remote: client.peer_addr().unwrap(),
            uid: Some(crate::platform::linux::own_uid()),
        };
        assert!(open_connections().unwrap().contains(&expected));
    }

    #[test]
    fn this_machines_listeners_can_be_read() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(ports().unwrap().contains(&port));
    }
}
