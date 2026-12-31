//! The TCP ports something is listening on, from `/proc/net/tcp` and `tcp6`,
//! which anyone may read.

use std::collections::BTreeSet;

use crate::platform::Result;

/// The state column of a listening socket (`TCP_LISTEN`).
const LISTEN: &str = "0A";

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

    #[test]
    fn this_machines_listeners_can_be_read() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(ports().unwrap().contains(&port));
    }
}
