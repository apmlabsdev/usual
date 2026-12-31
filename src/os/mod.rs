//! Everything that asks the operating system for facts. Nothing here opens a connection.
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

#[cfg(unix)]
pub(crate) mod unix;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(windows)]
pub use crate::win::{front, gpu, net, procs, services, shell, sign, startup, system};
#[cfg(target_os = "linux")]
pub use linux::{front, gpu, net, procs, services, shell, sign, startup, system};
#[cfg(target_os = "macos")]
pub use macos::{front, gpu, net, procs, services, shell, sign, startup, system};

/// One thing that starts with the computer, read-only.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StartupEntry {
    pub name: String,
    /// Executable path when known; empty for a shortcut that was not resolved.
    pub path: String,
    /// "you" or "all users".
    pub scope: String,
}

/// Test folders can provide startup entries in `startup.txt`: one per line, tab-separated
/// `name`, `path`, `scope`. Keeps tests and screenshots away from the real list.
pub fn test_startup(dir: &std::path::Path) -> Vec<StartupEntry> {
    let Ok(text) = std::fs::read_to_string(dir.join("startup.txt")) else { return Vec::new() };
    text.lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, '\t');
            let name = p.next()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let path = p.next().unwrap_or("").trim().to_string();
            let scope = p.next().unwrap_or("you").trim().to_string();
            Some(StartupEntry { name, path, scope })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawProc {
    pub pid: u32,
    pub name: String,
    /// Full path to the executable, or empty for kernel processes with no file.
    pub path: String,
    /// Unix seconds, 0 when the OS does not say.
    pub start: i64,
    /// CPU time used so far, in 100 ns units.
    pub cpu_time: u64,
    /// Memory in use, in bytes.
    pub mem: u64,
    /// Bytes read and written so far.
    pub io: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sign {
    /// Could not be checked, or not checked yet.
    #[default]
    Unknown,
    Signed,
    Unsigned,
    /// The file was changed after it was signed.
    Broken,
}

#[derive(Default)]
pub struct GpuReading {
    /// Percent of the busiest engine, per process and for the whole card.
    pub busy: std::collections::HashMap<u32, f32>,
    pub total: f32,
    /// Video memory in MB, per process and for the whole PC.
    pub memory: std::collections::HashMap<u32, f32>,
    pub memory_total: f32,
}

/// Width and height of extracted program icons.
pub const ICON: usize = 48;

#[cfg(windows)]
pub const OS_NAME: &str = "Windows";
#[cfg(target_os = "macos")]
pub const OS_NAME: &str = "macOS";
#[cfg(target_os = "linux")]
pub const OS_NAME: &str = "Linux";

#[cfg(windows)]
pub const TASK_MANAGER_NAME: &str = "Task Manager";
#[cfg(target_os = "macos")]
pub const TASK_MANAGER_NAME: &str = "Activity Monitor";
#[cfg(target_os = "linux")]
pub const TASK_MANAGER_NAME: &str = "System Monitor";

#[cfg(windows)]
pub const STARTUP_LABEL: &str = "Start with Windows";
#[cfg(not(windows))]
pub const STARTUP_LABEL: &str = "Start at login";

#[cfg(windows)]
pub const STARTUP_SETTINGS_NAME: &str = "Startup Apps";
#[cfg(target_os = "macos")]
pub const STARTUP_SETTINGS_NAME: &str = "Login Items";
#[cfg(target_os = "linux")]
pub const STARTUP_SETTINGS_NAME: &str = "Startup Applications";

#[cfg(windows)]
pub const APP_BIN: &str = "usual.exe";
#[cfg(not(windows))]
pub const APP_BIN: &str = "usual";

#[cfg(windows)]
pub const CTL_BIN: &str = "usual-ctl.exe";
#[cfg(not(windows))]
pub const CTL_BIN: &str = "usual-ctl";

/// Last path segment on both Windows (`\`) and Unix (`/`).
pub fn path_file_name(path: &str) -> Option<&str> {
    path.rsplit(['\\', '/']).next().filter(|s| !s.is_empty())
}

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

pub fn set_low_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        // Not "background mode": it also slows disk reads, and closing waits for a read to end.
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    #[cfg(unix)]
    unsafe {
        libc::nice(10);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses_do_not_count_as_internet() {
        for ip in [
            "127.0.0.1", "10.0.0.5", "192.168.1.9", "172.20.0.1", "169.254.3.3", "100.90.1.1",
            "0.0.0.0", "::1", "fe80::1", "fd12::1", "::ffff:192.168.1.2",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "172.64.0.1", "100.20.0.1", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn reads_startup_entries_from_a_test_folder() {
        let dir = std::env::temp_dir().join(format!("usual-startup-fixture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("startup.txt"), "Spotify\tC:\\Spotify.exe\tyou\nDiscord\t\tall users\n").unwrap();
        let v = test_startup(&dir);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], StartupEntry { name: "Spotify".into(), path: "C:\\Spotify.exe".into(), scope: "you".into() });
        assert_eq!(v[1], StartupEntry { name: "Discord".into(), path: "".into(), scope: "all users".into() });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn splits_file_names_on_all_platforms() {
        assert_eq!(path_file_name("C:\\Apps\\x.exe"), Some("x.exe"));
        assert_eq!(path_file_name("/usr/bin/firefox"), Some("firefox"));
        assert_eq!(path_file_name(""), None);
    }
}
