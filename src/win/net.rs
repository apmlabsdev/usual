//! Which processes are connected to the internet right now, from the table Windows already keeps.
//! Only reads the table: this app never connects to anything. Addresses are dropped at once.
use std::collections::HashSet;
use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
};

const ESTABLISHED: u32 = 5;

/// False for this PC, the local network, VPN and other private ranges.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_broadcast()
                || a.is_multicast()
                || (o[0] == 100 && (64..128).contains(&o[1])))
        }
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => is_public(IpAddr::V4(v4)),
            None => {
                let s = a.segments()[0];
                !(a.is_loopback()
                    || a.is_unspecified()
                    || a.is_multicast()
                    || s & 0xfe00 == 0xfc00
                    || s & 0xffc0 == 0xfe80)
            }
        },
    }
}

fn table(family: u32) -> Option<Vec<u32>> {
    let mut bytes = 64 * 1024u32;
    for _ in 0..5 {
        let mut buf = vec![0u32; bytes as usize / 4 + 1];
        let r = unsafe {
            GetExtendedTcpTable(
                buf.as_mut_ptr() as *mut c_void,
                &mut bytes,
                0,
                family,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            )
        };
        match r {
            0 => return Some(buf),
            122 => bytes += 16 * 1024, // the table grew
            _ => return None,
        }
    }
    None
}

/// Rows follow a `u32` count; every field in both row types is 4-byte aligned.
unsafe fn rows<T>(t: &[u32]) -> &[T] {
    let fits = (t.len() - 1) * 4 / std::mem::size_of::<T>();
    std::slice::from_raw_parts(t.as_ptr().add(1) as *const T, (t[0] as usize).min(fits))
}

pub fn online_pids() -> HashSet<u32> {
    let mut out = HashSet::new();
    if let Some(t) = table(2) {
        for r in unsafe { rows::<MIB_TCPROW_OWNER_PID>(&t) } {
            let ip = Ipv4Addr::from(r.dwRemoteAddr.to_ne_bytes());
            if r.dwState == ESTABLISHED && is_public(ip.into()) {
                out.insert(r.dwOwningPid);
            }
        }
    }
    if let Some(t) = table(23) {
        for r in unsafe { rows::<MIB_TCP6ROW_OWNER_PID>(&t) } {
            if r.dwState == ESTABLISHED && is_public(Ipv6Addr::from(r.ucRemoteAddr).into()) {
                out.insert(r.dwOwningPid);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses_do_not_count_as_internet() {
        for ip in ["127.0.0.1", "10.0.0.5", "192.168.1.9", "172.20.0.1", "169.254.3.3", "100.90.1.1",
            "0.0.0.0", "::1", "fe80::1", "fd12::1", "::ffff:192.168.1.2"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "172.64.0.1", "100.20.0.1", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }
}
