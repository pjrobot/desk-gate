//! The machines this one has lately talked to, from the system's ARP table
//! (`GetIpNetTable`), and the names of addresses. Neither needs privileges.
//!
//! The tables come back as bytes and are read as bytes, as in `tcp.rs`. IPv4
//! only, as on Linux.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Once;

use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetIpForwardTable, GetIpNetTable, MIB_IPNET_TYPE_DYNAMIC,
};
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, GetNameInfoW, NI_NAMEREQD, WSADATA, WSAStartup,
};

use super::tcp::u32_at;
use crate::platform::{BackendError, Result};

/// `ERROR_NO_DATA`: the table has no rows.
const NO_DATA: u32 = 232;

fn address_at(table: &[u8], offset: usize) -> Option<Ipv4Addr> {
    let bytes: [u8; 4] = table.get(offset..offset + 4)?.try_into().ok()?;
    Some(Ipv4Addr::from(bytes))
}

/// The learnt addresses in a `MIB_IPNETTABLE`: a count, then rows of the
/// interface, the hardware address's length and eight bytes for it, the
/// address, and how the entry came about. Broadcast and multicast entries
/// are not learnt but fixed.
fn learnt(table: &[u8]) -> Vec<Ipv4Addr> {
    const ROW: usize = 24;
    let count = u32_at(table, 0).unwrap_or(0) as usize;
    (0..count)
        .filter_map(|index| {
            let row = 4 + index * ROW;
            let kind = u32_at(table, row + 20)?;
            (kind == MIB_IPNET_TYPE_DYNAMIC as u32).then_some(())?;
            address_at(table, row + 16)
        })
        .collect()
}

/// The next hops of the default routes in a `MIB_IPFORWARDTABLE`: a count,
/// then rows of fourteen four-byte fields, the first four the destination,
/// its mask, a policy and the next hop.
fn routers(table: &[u8]) -> Vec<Ipv4Addr> {
    const ROW: usize = 56;
    let count = u32_at(table, 0).unwrap_or(0) as usize;
    (0..count)
        .filter_map(|index| {
            let row = 4 + index * ROW;
            (address_at(table, row)?.is_unspecified()
                && address_at(table, row + 4)?.is_unspecified())
            .then_some(())?;
            address_at(table, row + 12)
        })
        .collect()
}

/// The bytes `call` writes into a buffer of the size it asks for.
fn table(call: impl Fn(*mut u32, &mut u32) -> u32) -> Result<Vec<u8>> {
    let mut size: u32 = 0;
    // It can grow between the call that sizes it and the one that reads it.
    for _ in 0..4 {
        let mut buffer = vec![0u32; (size as usize).div_ceil(4)];
        size = (buffer.len() * 4) as u32;
        match call(buffer.as_mut_ptr(), &mut size) {
            0 => return Ok(buffer.iter().flat_map(|word| word.to_ne_bytes()).collect()),
            NO_DATA => return Ok(Vec::new()),
            ERROR_INSUFFICIENT_BUFFER => {}
            other => {
                return Err(BackendError::new(format!(
                    "can't read the neighbours: {}",
                    super::describe(other)
                )));
            }
        }
    }
    Err(BackendError::new(
        "can't read the neighbours: the table kept growing",
    ))
}

#[allow(unsafe_code)]
fn arp_table() -> Result<Vec<u8>> {
    // SAFETY: `table` gives a buffer writable for `size` bytes, and the
    // function writes no more than that.
    table(|buffer, size| unsafe { GetIpNetTable(buffer.cast(), size, 0) })
}

#[allow(unsafe_code)]
fn route_table() -> Result<Vec<u8>> {
    // SAFETY: as in `arp_table`.
    table(|buffer, size| unsafe { GetIpForwardTable(buffer.cast(), size, 0) })
}

/// The neighbours, without the routers, which are nobody's client.
pub fn neighbours() -> Result<Vec<Ipv4Addr>> {
    let routers = routers(&route_table().unwrap_or_default());
    let mut found = learnt(&arp_table()?);
    found.retain(|address| !routers.contains(address));
    Ok(found)
}

/// `address` as a `SOCKADDR_IN` or `SOCKADDR_IN6` with everything else zero,
/// in words so that it is aligned, and its length in bytes.
fn socket_address(address: IpAddr) -> ([u32; 7], i32) {
    let mut bytes = [0u8; 28];
    let (family, length) = match address {
        IpAddr::V4(ip) => {
            bytes[4..8].copy_from_slice(&ip.octets());
            (AF_INET, 16)
        }
        IpAddr::V6(ip) => {
            bytes[8..24].copy_from_slice(&ip.octets());
            (AF_INET6, 28)
        }
    };
    bytes[..2].copy_from_slice(&family.to_ne_bytes());
    let mut words = [0u32; 7];
    for (word, chunk) in words.iter_mut().zip(bytes.chunks_exact(4)) {
        *word = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    (words, length)
}

/// The name of `address`, from wherever this system looks names up.
#[allow(unsafe_code)]
pub fn name_of(address: IpAddr) -> Option<String> {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let mut data = WSADATA::default();
        // SAFETY: `data` is writable. Never cleaned up: it lasts as long as
        // the process. If it fails, so does the lookup below.
        unsafe { WSAStartup(0x0202, &mut data) };
    });
    let (socket, length) = socket_address(address);
    let mut name = [0u16; 1025];
    // SAFETY: `socket` holds a socket address of `length` bytes, `name` is
    // writable for the length given, and no service name is asked for.
    let status = unsafe {
        GetNameInfoW(
            socket.as_ptr().cast(),
            length,
            name.as_mut_ptr(),
            name.len() as u32,
            std::ptr::null_mut(),
            0,
            NI_NAMEREQD as i32,
        )
    };
    let end = name.iter().position(|&unit| unit == 0)?;
    (status == 0)
        .then(|| String::from_utf16(&name[..end]).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table_of(rows: &[Vec<u8>]) -> Vec<u8> {
        let mut table = (rows.len() as u32).to_ne_bytes().to_vec();
        table.extend(rows.concat());
        table
    }

    #[test]
    fn only_learnt_neighbours_count() {
        let row = |address: [u8; 4], kind: u32| {
            let mut row = [7u32.to_ne_bytes(), 6u32.to_ne_bytes()].concat();
            row.extend([2, 0, 0, 0, 0, 20, 0, 0]);
            row.extend(address);
            row.extend(kind.to_ne_bytes());
            row
        };
        let mut table = table_of(&[
            row([192, 0, 2, 20], 3),
            row([192, 0, 2, 255], 4),
            row([192, 0, 2, 21], 2),
            row([192, 0, 2, 22], 3),
        ]);
        let [first, last] = [20, 22].map(|n| Ipv4Addr::new(192, 0, 2, n));
        assert_eq!(learnt(&table), [first, last]);
        table.truncate(table.len() - 1);
        assert_eq!(learnt(&table), [first]);
        assert_eq!(learnt(&[]), []);
    }

    #[test]
    fn a_default_routes_next_hop_is_a_router() {
        let row = |destination: [u8; 4], mask: [u8; 4], hop: [u8; 4]| {
            let mut row = [destination, mask, [0; 4], hop].concat();
            row.resize(56, 0);
            row
        };
        let table = table_of(&[
            row([0; 4], [0; 4], [192, 0, 2, 254]),
            row([192, 0, 2, 0], [255, 255, 255, 0], [192, 0, 2, 1]),
        ]);
        assert_eq!(routers(&table), [Ipv4Addr::new(192, 0, 2, 254)]);
    }

    #[test]
    fn this_machines_neighbours_can_be_read() {
        // There may be none.
        neighbours().unwrap();
    }

    #[test]
    fn this_machine_can_name_itself() {
        assert!(name_of(IpAddr::V4(Ipv4Addr::LOCALHOST)).is_some());
        assert!(name_of("::1".parse().unwrap()).is_some());
    }
}
