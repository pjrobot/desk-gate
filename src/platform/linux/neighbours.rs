//! The machines this one has lately talked to, from the kernel's ARP table,
//! and the names of addresses. Neither needs privileges.
//!
//! IPv4 only: the machines on a network are nearly all in it, and over IPv6
//! they mostly show link-local and short-lived addresses, no use for gating.

use std::net::{IpAddr, Ipv4Addr};
use std::process::{Command, Stdio};

use crate::platform::Result;

/// An entry that has an answer (`ATF_COM`).
const COMPLETE: u32 = 0x2;
/// A route through another machine (`RTF_GATEWAY`).
const GATEWAY: u32 = 0x2;

fn flags(field: &str) -> Option<u32> {
    u32::from_str_radix(field.trim_start_matches("0x"), 16).ok()
}

/// The addresses in the text of `/proc/net/arp`: a heading, then rows of
/// address, hardware type, flags, hardware address, mask and device.
fn answered(arp: &str) -> impl Iterator<Item = Ipv4Addr> {
    arp.lines().skip(1).filter_map(|row| {
        let mut fields = row.split_whitespace();
        let address = fields.next()?.parse().ok()?;
        (flags(fields.nth(1)?)? & COMPLETE != 0).then_some(address)
    })
}

/// The routers in the text of `/proc/net/route`: a heading, then rows of
/// device, destination, gateway and flags, the addresses as the kernel holds
/// them in memory.
fn routers(route: &str) -> Vec<Ipv4Addr> {
    route
        .lines()
        .skip(1)
        .filter_map(|row| {
            let mut fields = row.split_whitespace().skip(2);
            let gateway = u32::from_str_radix(fields.next()?, 16).ok()?;
            (flags(fields.next()?)? & GATEWAY != 0).then(|| Ipv4Addr::from(gateway.to_ne_bytes()))
        })
        .collect()
}

/// The neighbours, without the routers, which are nobody's client.
pub fn neighbours() -> Result<Vec<Ipv4Addr>> {
    let routers = routers(&std::fs::read_to_string("/proc/net/route").unwrap_or_default());
    Ok(answered(&std::fs::read_to_string("/proc/net/arp")?)
        .filter(|address| !routers.contains(address))
        .collect())
}

/// The name of `address`, from wherever this system looks names up. `getent`
/// asks as the C library would, which this program does without.
pub fn name_of(address: IpAddr) -> Option<String> {
    let output = Command::new("/usr/bin/getent")
        .args(["hosts", &address.to_string()])
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    // The address, then its name and any others.
    String::from_utf8(output.stdout)
        .ok()?
        .split_whitespace()
        .nth(1)
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Rows as the kernel writes them.
    #[test]
    fn only_neighbours_that_answered_count() {
        let arp = "IP address       HW type     Flags       HW address            Mask     Device
192.0.2.20       0x1         0x2         02:00:00:00:00:14     *        eth0
192.0.2.21       0x1         0x0         00:00:00:00:00:00     *        eth0
garbage
";
        assert_eq!(
            answered(arp).collect::<Vec<_>>(),
            [Ipv4Addr::new(192, 0, 2, 20)]
        );
        assert_eq!(answered("").count(), 0);
    }

    #[cfg(target_endian = "little")]
    #[test]
    fn a_routes_gateway_is_a_router() {
        let route = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask
eth0\t00000000\tFE0200C0\t0003\t0\t0\t100\t00000000
eth0\t000200C0\t00000000\t0001\t0\t0\t100\t00FFFFFF
";
        assert_eq!(routers(route), [Ipv4Addr::new(192, 0, 2, 254)]);
    }

    #[test]
    fn this_machines_neighbours_can_be_read() {
        // There may be none; the table is there all the same.
        assert!(neighbours().is_ok());
    }

    #[test]
    fn this_machine_can_name_itself() {
        if !std::path::Path::new("/usr/bin/getent").exists() {
            crate::skipped("this_machine_can_name_itself", "no getent");
            return;
        }
        // From /etc/hosts, so no name server is asked.
        assert!(name_of(IpAddr::V4(Ipv4Addr::LOCALHOST)).is_some());
    }
}
