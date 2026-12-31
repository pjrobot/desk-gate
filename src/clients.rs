//! Who might be worth gating, to offer instead of asking for an address or a
//! name to be typed: the machines and accounts connected to a gated port now,
//! the machines this one has lately talked to, and the accounts here.
//!
//! Only an offer: nothing is gated until the person says so.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::platform::Connection;

/// The uids distributions give to people. Those outside it are services'.
const PEOPLE: std::ops::Range<u32> = 1000..60_000;
const NOBODY: u32 = 65_534;
/// The daemon's own account, which uses no gated service.
const DAEMON: &str = "desk-gate";

/// Another machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Machine {
    pub address: IpAddr,
    /// Whether it has a connection open to a gated port.
    pub connected: bool,
}

/// An account on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Account {
    pub name: String,
    /// Whether it has a connection open to a gated port.
    pub connected: bool,
    /// Whether it is a service's and not a person's, going by its number.
    pub service: bool,
}

/// The machines connected to `ports`, then the rest of `neighbours`, each in
/// order of address. This machine's own addresses are left out, and so are
/// link-local ones, which mean nothing without the interface.
pub fn machines(
    connections: &[Connection],
    neighbours: &[Ipv4Addr],
    ports: &[u16],
) -> Vec<Machine> {
    let own: BTreeSet<IpAddr> = connections.iter().map(|c| c.local.ip()).collect();
    let other = |ip: &IpAddr| {
        !own.contains(ip)
            && !ip.is_loopback()
            && !ip.is_unspecified()
            && !ip.is_multicast()
            && match ip {
                IpAddr::V4(ip) => !ip.is_link_local() && !ip.is_broadcast(),
                IpAddr::V6(ip) => !ip.is_unicast_link_local(),
            }
    };
    let connected: BTreeSet<IpAddr> = connections
        .iter()
        .filter(|c| ports.contains(&c.local.port()))
        .map(|c| c.remote.ip())
        .filter(other)
        .collect();
    let seen: BTreeSet<IpAddr> = neighbours
        .iter()
        .map(|&ip| IpAddr::V4(ip))
        .filter(|ip| other(ip) && !connected.contains(ip))
        .collect();
    let machine = |connected| move |address| Machine { address, connected };
    connected
        .into_iter()
        .map(machine(true))
        .chain(seen.into_iter().map(machine(false)))
        .collect()
}

/// The accounts in the text of `/etc/passwd` that could be gated, by name.
/// Root and `own_uid`, the person asking, can't be.
pub fn accounts(
    passwd: &str,
    connections: &[Connection],
    ports: &[u16],
    own_uid: u32,
) -> Vec<Account> {
    // This machine's end of a connection to itself that is the client's.
    let connected: BTreeSet<u32> = connections
        .iter()
        .filter(|c| {
            ports.contains(&c.remote.port())
                && (c.remote.ip().is_loopback() || c.remote.ip() == c.local.ip())
        })
        .filter_map(|c| c.uid)
        .collect();
    let mut accounts: Vec<Account> = passwd
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next().filter(|name| !name.is_empty())?;
            let uid: u32 = fields.nth(1)?.parse().ok()?;
            (![0, NOBODY, own_uid].contains(&uid) && name != DAEMON).then(|| Account {
                name: name.to_string(),
                connected: connected.contains(&uid),
                service: !PEOPLE.contains(&uid),
            })
        })
        .collect();
    accounts.sort_by(|a, b| a.name.cmp(&b.name));
    accounts
}

/// The names `lookup` knows for `addresses`, as far as they come within
/// `patience`. A lookup can hang for as long as a name server does, so each
/// has a thread, and one that is late is left to end by itself.
pub fn names(
    addresses: Vec<IpAddr>,
    patience: Duration,
    lookup: fn(IpAddr) -> Option<String>,
) -> BTreeMap<IpAddr, String> {
    let deadline = Instant::now() + patience;
    let (tell, told) = mpsc::channel();
    // More than a home or an office has; each costs a thread.
    for address in addresses.into_iter().take(64) {
        let tell = tell.clone();
        let _ = std::thread::Builder::new().spawn(move || {
            if let Some(name) = lookup(address).as_deref().and_then(host_name) {
                let _ = tell.send((address, name));
            }
        });
    }
    drop(tell);
    let mut names = BTreeMap::new();
    while let Ok((address, name)) =
        told.recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        names.insert(address, name);
    }
    names
}

/// `text` if it could be a host's name. It comes from whoever runs the name
/// server, so anything else is not shown.
fn host_name(text: &str) -> Option<String> {
    let name = text.trim_end_matches('.');
    let fits = (1..=253).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
    // An address is no name.
    (fits && name.parse::<IpAddr>().is_err()).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(local: &str, remote: &str, uid: u32) -> Connection {
        Connection {
            local: local.parse().unwrap(),
            remote: remote.parse().unwrap(),
            uid: Some(uid),
        }
    }

    #[test]
    fn connected_machines_come_first_and_only_other_machines_are_offered() {
        let connections = [
            connection("192.0.2.1:11434", "192.0.2.30:50000", 0),
            connection("192.0.2.1:11434", "192.0.2.30:50001", 0),
            connection("[2001:db8::1]:11434", "[2001:db8::30]:50000", 0),
            // Not to a gated port, from here, over loopback, link-local.
            connection("192.0.2.1:22", "192.0.2.40:50000", 0),
            connection("192.0.2.1:11434", "192.0.2.1:50000", 0),
            connection("127.0.0.1:11434", "127.0.0.1:50000", 0),
            connection("[fe80::1]:11434", "[fe80::2]:50000", 0),
        ];
        let neighbours =
            ["192.0.2.100", "192.0.2.20", "192.0.2.30", "192.0.2.1"].map(|ip| ip.parse().unwrap());
        let found: Vec<_> = machines(&connections, &neighbours, &[11434])
            .into_iter()
            .map(|m| (m.address.to_string(), m.connected))
            .collect();
        assert_eq!(
            found,
            [
                ("192.0.2.30".to_string(), true),
                ("2001:db8::30".to_string(), true),
                ("192.0.2.20".to_string(), false),
                ("192.0.2.100".to_string(), false),
            ]
        );
    }

    #[test]
    fn accounts_that_cannot_be_gated_are_left_out_and_services_told_apart() {
        let passwd = "root:x:0:0::/root:/bin/bash\n\
            nobody:x:65534:65534::/:/usr/bin/nologin\n\
            desk-gate:x:970:970::/:/usr/bin/nologin\n\
            me:x:1000:1000::/home/me:/bin/bash\n\
            guest:x:1001:1001::/home/guest:/bin/bash\n\
            ci-runner:x:969:969::/:/usr/bin/nologin\n\
            broken\n";
        let connections = [
            // The runner's end, and the service's end of the same connection.
            connection("127.0.0.1:50000", "127.0.0.1:11434", 969),
            connection("127.0.0.1:11434", "127.0.0.1:50000", 1001),
            // To the same port on another machine.
            connection("192.0.2.1:50001", "192.0.2.9:11434", 1001),
        ];
        assert_eq!(
            accounts(passwd, &connections, &[11434], 1000),
            [
                Account {
                    name: "ci-runner".to_string(),
                    connected: true,
                    service: true
                },
                Account {
                    name: "guest".to_string(),
                    connected: false,
                    service: false
                },
            ]
        );
    }

    #[test]
    fn names_that_are_late_missing_or_not_names_are_left_out() {
        fn lookup(address: IpAddr) -> Option<String> {
            match address.to_string().as_str() {
                "192.0.2.1" => Some("build-box.example.".to_string()),
                "192.0.2.2" => Some("<b>not a name</b>".to_string()),
                "192.0.2.3" => {
                    std::thread::sleep(Duration::from_secs(20));
                    Some("late".to_string())
                }
                "192.0.2.4" => Some("192.0.2.4".to_string()),
                _ => None,
            }
        }
        let addresses = (1..=5).map(|n| IpAddr::from([192, 0, 2, n])).collect();
        let start = Instant::now();
        let found = names(addresses, Duration::from_millis(500), lookup);
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            [(
                IpAddr::from([192, 0, 2, 1]),
                "build-box.example".to_string()
            )]
        );
    }
}
