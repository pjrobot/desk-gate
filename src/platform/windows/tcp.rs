//! The gated clients' open connections, read from the system's TCP table
//! (`GetExtendedTcpTable`), for [`Enforcer::connections`], all the open ones,
//! and the ports something is listening on.
//!
//! The table comes back as bytes and is read as bytes here, field by field,
//! so the only unsafe step is the call that fills the buffer.
//!
//! [`Enforcer::connections`]: crate::platform::Enforcer::connections

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP_STATE_ESTAB, TCP_TABLE_CLASS, TCP_TABLE_OWNER_PID_CONNECTIONS,
    TCP_TABLE_OWNER_PID_LISTENER,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};

use crate::platform::{self, BackendError, Result};
use crate::ruleset::Gate;

/// One connection: the port on this machine and the address at the far end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Connection {
    V4(u16, Ipv4Addr),
    V6(u16, Ipv6Addr),
}

pub(super) fn u32_at(table: &[u8], offset: usize) -> Option<u32> {
    let bytes = table.get(offset..offset + 4)?;
    Some(u32::from_ne_bytes(bytes.try_into().ok()?))
}

/// A port as the table holds it: network byte order in the first two bytes
/// of a four-byte field.
fn port_at(table: &[u8], offset: usize) -> Option<u16> {
    let bytes = table.get(offset..offset + 2)?;
    Some(u16::from_be_bytes(bytes.try_into().ok()?))
}

/// The rows of a `MIB_TCPTABLE_OWNER_PID`: a count, then rows of six
/// four-byte fields (state, local address, local port, remote address,
/// remote port, process).
fn rows_v4(table: &[u8]) -> Vec<Connection> {
    const ROW: usize = 24;
    let count = u32_at(table, 0).unwrap_or(0) as usize;
    (0..count)
        .filter_map(|index| {
            let row = 4 + index * ROW;
            let port = port_at(table, row + 8)?;
            let remote: [u8; 4] = table.get(row + 12..row + 16)?.try_into().ok()?;
            Some(Connection::V4(port, Ipv4Addr::from(remote)))
        })
        .collect()
}

/// The rows of a `MIB_TCP6TABLE_OWNER_PID`: a count, then rows of a
/// sixteen-byte local address, its scope, the local port, a sixteen-byte
/// remote address, its scope, the remote port, the state and the process.
fn rows_v6(table: &[u8]) -> Vec<Connection> {
    const ROW: usize = 56;
    let count = u32_at(table, 0).unwrap_or(0) as usize;
    (0..count)
        .filter_map(|index| {
            let row = 4 + index * ROW;
            let port = port_at(table, row + 20)?;
            let remote: [u8; 16] = table.get(row + 24..row + 40)?.try_into().ok()?;
            Some(Connection::V6(port, Ipv6Addr::from(remote)))
        })
        .collect()
}

fn gated(gate: &Gate, connection: Connection) -> bool {
    match connection {
        Connection::V4(port, remote) => gate.ports.contains(&port) && gate.v4.contains(&remote),
        // A listener on both families sees an IPv4 client as a mapped address.
        Connection::V6(port, remote) => {
            gate.ports.contains(&port)
                && (gate.v6.contains(&remote)
                    || remote
                        .to_ipv4_mapped()
                        .is_some_and(|mapped| gate.v4.contains(&mapped)))
        }
    }
}

/// The TCP table for one address family, with the rows `class` asks for, as
/// the bytes the system wrote.
#[allow(unsafe_code)]
fn table(family: u16, class: TCP_TABLE_CLASS) -> Result<Vec<u8>> {
    // The table can grow between the call that sizes it and the one that
    // reads it, so ask a few times.
    let mut size: u32 = 0;
    for _ in 0..4 {
        // u32 elements, so the count at the start is aligned as the
        // structure wants.
        let mut buffer = vec![0u32; (size as usize).div_ceil(4)];
        size = (buffer.len() * 4) as u32;
        // SAFETY: `buffer` is writable for `size` bytes (or is empty with a
        // size of 0, which only asks how much is needed), and the function
        // writes no more than `size`.
        let status = unsafe {
            GetExtendedTcpTable(
                buffer.as_mut_ptr().cast(),
                &mut size,
                0,
                u32::from(family),
                class,
                0,
            )
        };
        match status {
            0 => {
                return Ok(buffer.iter().flat_map(|word| word.to_ne_bytes()).collect());
            }
            ERROR_INSUFFICIENT_BUFFER => {}
            other => {
                return Err(BackendError::new(format!(
                    "can't read the TCP connections: {}",
                    super::describe(other)
                )));
            }
        }
    }
    Err(BackendError::new(
        "can't read the TCP connections: the table kept growing",
    ))
}

/// How many connections the gated sources have open to the gated ports.
pub fn count(gate: &Gate) -> Result<usize> {
    let mut connections = Vec::new();
    if !gate.v4.is_empty() {
        connections.extend(rows_v4(&table(AF_INET, TCP_TABLE_OWNER_PID_CONNECTIONS)?));
    }
    if !gate.v4.is_empty() || !gate.v6.is_empty() {
        connections.extend(rows_v6(&table(AF_INET6, TCP_TABLE_OWNER_PID_CONNECTIONS)?));
    }
    Ok(connections
        .into_iter()
        .filter(|connection| gated(gate, *connection))
        .count())
}

/// What `read` makes of each row of a table: a count, then rows of `size`
/// bytes.
fn ends<T>(table: &[u8], size: usize, read: impl Fn(&[u8]) -> Option<T>) -> Vec<T> {
    let count = u32_at(table, 0).unwrap_or(0) as usize;
    (0..count)
        .filter_map(|index| {
            let start = 4 + index * size;
            read(table.get(start..start + size)?)
        })
        .collect()
}

/// One end of a row: the address, of `N` bytes, and the port at the offsets
/// given.
fn end<const N: usize>(row: &[u8], address: usize, port: usize) -> Option<SocketAddr>
where
    IpAddr: From<[u8; N]>,
{
    let bytes = <[u8; N]>::try_from(row.get(address..address + N)?).ok()?;
    Some(SocketAddr::new(
        IpAddr::from(bytes).to_canonical(),
        port_at(row, port)?,
    ))
}

fn is_open(row: &[u8], state: usize) -> bool {
    u32_at(row, state) == Some(MIB_TCP_STATE_ESTAB as u32)
}

fn established_v4(table: &[u8]) -> Vec<platform::Connection> {
    ends(table, 24, |row| {
        is_open(row, 0).then_some(())?;
        Some(platform::Connection {
            local: end::<4>(row, 4, 8)?,
            remote: end::<4>(row, 12, 16)?,
            uid: None,
        })
    })
}

fn established_v6(table: &[u8]) -> Vec<platform::Connection> {
    ends(table, 56, |row| {
        is_open(row, 48).then_some(())?;
        Some(platform::Connection {
            local: end::<16>(row, 0, 20)?,
            remote: end::<16>(row, 24, 44)?,
            uid: None,
        })
    })
}

/// The TCP connections open on this machine.
pub fn open_connections() -> Result<Vec<platform::Connection>> {
    let mut open = established_v4(&table(AF_INET, TCP_TABLE_OWNER_PID_CONNECTIONS)?);
    open.extend(established_v6(&table(
        AF_INET6,
        TCP_TABLE_OWNER_PID_CONNECTIONS,
    )?));
    Ok(open)
}

/// The addresses and ports something is listening on. A listener's row is laid
/// out as a connection's, with nothing at the far end.
pub fn listeners() -> Result<Vec<SocketAddr>> {
    let mut found = ends(&table(AF_INET, TCP_TABLE_OWNER_PID_LISTENER)?, 24, |row| {
        end::<4>(row, 4, 8)
    });
    found.extend(ends(
        &table(AF_INET6, TCP_TABLE_OWNER_PID_LISTENER)?,
        56,
        |row| end::<16>(row, 0, 20),
    ));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> Gate {
        Gate {
            ports: vec![11434],
            v4: vec![Ipv4Addr::new(192, 0, 2, 20)],
            v6: vec!["2001:db8::20".parse().unwrap()],
            uids: Vec::new(),
            open_ttl: 60,
            drain_seconds: 120,
        }
    }

    fn row_v4(local_port: u16, remote: [u8; 4]) -> Vec<u8> {
        let mut row = Vec::new();
        row.extend(5u32.to_ne_bytes()); // established
        row.extend([192, 0, 2, 1]);
        row.extend(local_port.to_be_bytes());
        row.extend([0, 0]);
        row.extend(remote);
        row.extend(50_000u16.to_be_bytes());
        row.extend([0, 0]);
        row.extend(4321u32.to_ne_bytes());
        row
    }

    fn row_v6(local_port: u16, remote: Ipv6Addr) -> Vec<u8> {
        let mut row = Vec::new();
        row.extend("2001:db8::1".parse::<Ipv6Addr>().unwrap().octets());
        row.extend(0u32.to_ne_bytes());
        row.extend(local_port.to_be_bytes());
        row.extend([0, 0]);
        row.extend(remote.octets());
        row.extend(0u32.to_ne_bytes());
        row.extend(50_000u16.to_be_bytes());
        row.extend([0, 0]);
        row.extend(5u32.to_ne_bytes());
        row.extend(4321u32.to_ne_bytes());
        row
    }

    fn table_of(rows: &[Vec<u8>]) -> Vec<u8> {
        let mut table = (rows.len() as u32).to_ne_bytes().to_vec();
        for row in rows {
            table.extend(row);
        }
        table
    }

    #[test]
    fn only_a_gated_source_on_a_gated_port_counts() {
        let table = table_of(&[
            row_v4(11434, [192, 0, 2, 20]),
            row_v4(11434, [192, 0, 2, 99]),
            row_v4(8080, [192, 0, 2, 20]),
        ]);
        let rows = rows_v4(&table);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], Connection::V4(11434, Ipv4Addr::new(192, 0, 2, 20)));
        let gate = gate();
        assert_eq!(rows.iter().filter(|row| gated(&gate, **row)).count(), 1);
    }

    #[test]
    fn ipv6_rows_count_and_so_does_an_ipv4_client_seen_as_a_mapped_address() {
        let table = table_of(&[
            row_v6(11434, "2001:db8::20".parse().unwrap()),
            row_v6(11434, "::ffff:192.0.2.20".parse().unwrap()),
            row_v6(11434, "2001:db8::99".parse().unwrap()),
            row_v6(443, "2001:db8::20".parse().unwrap()),
        ]);
        let rows = rows_v6(&table);
        assert_eq!(rows.len(), 4);
        let gate = gate();
        assert_eq!(rows.iter().filter(|row| gated(&gate, **row)).count(), 2);
    }

    #[test]
    fn a_table_cut_short_yields_the_rows_that_are_whole() {
        let mut table = table_of(&[
            row_v4(11434, [192, 0, 2, 20]),
            row_v4(11434, [192, 0, 2, 20]),
        ]);
        table.truncate(4 + 24 + 10);
        assert_eq!(rows_v4(&table).len(), 1);
        assert_eq!(rows_v4(&[]).len(), 0);
        assert_eq!(rows_v6(&[1, 0]).len(), 0);
    }

    #[test]
    fn this_machines_table_can_be_read() {
        // A real connection to a gated port from a gated address is counted.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let gate = Gate {
            ports: vec![port],
            v4: vec![Ipv4Addr::LOCALHOST],
            v6: Vec::new(),
            uids: Vec::new(),
            open_ttl: 60,
            drain_seconds: 120,
        };
        assert_eq!(count(&gate), Ok(0));
        let _client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let _served = listener.accept().unwrap();
        // Both ends are on this machine, and each row is one end; only the
        // listener's end has the gated port as its local port.
        assert_eq!(count(&gate), Ok(1));
    }

    #[test]
    fn open_connections_have_both_ends() {
        let read = |open: Vec<platform::Connection>| {
            open.iter()
                .map(|c| format!("{} {}", c.local, c.remote))
                .collect::<Vec<_>>()
        };
        let mut closing = row_v4(11434, [192, 0, 2, 21]);
        closing[..4].copy_from_slice(&11u32.to_ne_bytes());
        let table = table_of(&[row_v4(11434, [192, 0, 2, 20]), closing]);
        assert_eq!(
            read(established_v4(&table)),
            ["192.0.2.1:11434 192.0.2.20:50000"]
        );
        let table = table_of(&[
            row_v6(11434, "2001:db8::20".parse().unwrap()),
            row_v6(11434, "::ffff:192.0.2.20".parse().unwrap()),
        ]);
        assert_eq!(
            read(established_v6(&table)),
            [
                "[2001:db8::1]:11434 [2001:db8::20]:50000",
                "[2001:db8::1]:11434 192.0.2.20:50000",
            ]
        );
    }

    #[test]
    fn a_real_connection_is_found() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let expected = platform::Connection {
            local: client.local_addr().unwrap(),
            remote: client.peer_addr().unwrap(),
            uid: None,
        };
        assert!(open_connections().unwrap().contains(&expected));
    }

    #[test]
    fn this_machines_listeners_can_be_read() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let v4 = listener.local_addr().unwrap();
        assert!(listeners().unwrap().contains(&v4));
        let listener = std::net::TcpListener::bind("[::1]:0").unwrap();
        let v6 = listener.local_addr().unwrap();
        assert!(listeners().unwrap().contains(&v6));
    }
}
