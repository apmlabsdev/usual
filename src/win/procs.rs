//! Every process on the PC, without admin rights.
//!
//! Two calls to `NtQuerySystemInformation`: class 5 lists all processes with their use, class 88
//! gives the file behind any process id. Class 88 is not documented by Microsoft; if it stops
//! working, `path_of` falls back to `QueryFullProcessImageNameW`, which sees fewer processes.
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{null_mut, read_unaligned};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Storage::FileSystem::{GetLogicalDrives, QueryDosDeviceW};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::wide;

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(class: i32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

const LENGTH_MISMATCH: i32 = 0xC0000004u32 as i32;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawProc {
    pub pid: u32,
    pub name: String,
    /// `C:\...`, or empty for the few parts of Windows that have no file.
    pub path: String,
    /// Unix seconds, 0 when Windows does not say.
    pub start: i64,
    /// CPU time used so far, in 100 ns units.
    pub cpu_time: u64,
    /// Private memory in use, in bytes (the number Task Manager shows).
    pub mem: u64,
    /// Bytes read and written so far.
    pub io: u64,
}

pub fn filetime_to_unix(ft: i64) -> i64 {
    if ft <= 0 {
        0
    } else {
        ft / 10_000_000 - 11_644_473_600
    }
}

/// Turns `\Device\HarddiskVolume3\...` into `C:\...`.
struct Drives(Vec<(String, String)>);

impl Drives {
    fn read() -> Self {
        let mask = unsafe { GetLogicalDrives() };
        let mut v = Vec::new();
        for i in 0..26u8 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = format!("{}:", (b'A' + i) as char);
            let mut buf = [0u16; 512];
            let n = unsafe { QueryDosDeviceW(wide(&letter).as_ptr(), buf.as_mut_ptr(), 512) };
            if n > 0 {
                v.push((unsafe { super::from_wide_ptr(buf.as_ptr()) }, letter));
            }
        }
        Drives(v)
    }

    fn to_dos(&self, nt: &str) -> Option<String> {
        self.0.iter().find_map(|(dev, letter)| {
            let rest = nt.strip_prefix(dev.as_str())?;
            rest.starts_with('\\').then(|| format!("{letter}{rest}"))
        })
    }
}

fn nt_path(pid: u32) -> Option<String> {
    #[repr(C)]
    struct Info {
        pid: usize,
        len: u16,
        max: u16,
        buf: *mut u16,
    }
    let mut buf = vec![0u16; 2048];
    let mut info = Info { pid: pid as usize, len: 0, max: 4096, buf: buf.as_mut_ptr() };
    let status = unsafe {
        NtQuerySystemInformation(
            88,
            &mut info as *mut _ as *mut c_void,
            std::mem::size_of::<Info>() as u32,
            null_mut(),
        )
    };
    let n = (info.len as usize / 2).min(buf.len());
    (status == 0 && n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
}

fn documented_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 2048];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n);
        CloseHandle(h);
        (ok != 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// Lists processes and remembers the path of each one, so only new processes cost a lookup.
pub struct Lister {
    drives: Drives,
    paths: HashMap<(u32, i64), String>,
    buf: Vec<u64>,
}

impl Default for Lister {
    fn default() -> Self {
        Lister { drives: Drives::read(), paths: HashMap::new(), buf: vec![0; 128 * 1024] }
    }
}

impl Lister {
    fn path_of(&mut self, pid: u32) -> String {
        if let Some(nt) = nt_path(pid) {
            if let Some(p) = self.drives.to_dos(&nt) {
                return p;
            }
            // A drive plugged in after start.
            self.drives = Drives::read();
            if let Some(p) = self.drives.to_dos(&nt) {
                return p;
            }
        }
        documented_path(pid).unwrap_or_default()
    }

    pub fn snapshot(&mut self) -> Result<Vec<RawProc>, String> {
        loop {
            let bytes = (self.buf.len() * 8) as u32;
            let st = unsafe {
                NtQuerySystemInformation(5, self.buf.as_mut_ptr() as *mut c_void, bytes, null_mut())
            };
            if st == LENGTH_MISMATCH && self.buf.len() < 8 * 1024 * 1024 {
                let n = self.buf.len() * 2;
                self.buf.resize(n, 0);
                continue;
            }
            if st != 0 {
                return Err(format!("Windows did not list the processes (0x{:x})", st as u32));
            }
            break;
        }
        let mut out = Vec::with_capacity(400);
        let mut at = self.buf.as_ptr() as *const u8;
        // SAFETY: Windows filled the buffer with entries chained by their first field (0 = last).
        // Offsets are those of SYSTEM_PROCESS_INFORMATION on 64-bit Windows.
        unsafe {
            loop {
                let u64_at = |o: usize| read_unaligned(at.add(o) as *const u64);
                let pid = u64_at(80) as u32;
                let name_len = read_unaligned(at.add(56) as *const u16) as usize / 2;
                let name_ptr = read_unaligned(at.add(64) as *const *const u16);
                let name = if name_ptr.is_null() {
                    "Idle".to_string()
                } else {
                    String::from_utf16_lossy(std::slice::from_raw_parts(name_ptr, name_len))
                };
                out.push(RawProc {
                    pid,
                    name,
                    path: String::new(),
                    start: filetime_to_unix(u64_at(32) as i64),
                    cpu_time: u64_at(40) + u64_at(48),
                    mem: u64_at(8),
                    io: u64_at(232).wrapping_add(u64_at(240)),
                });
                let next = read_unaligned(at as *const u32) as usize;
                if next == 0 {
                    break;
                }
                at = at.add(next);
            }
        }
        let mut keep = HashMap::with_capacity(out.len());
        for p in &mut out {
            let id = (p.pid, p.start);
            p.path = match self.paths.remove(&id) {
                Some(s) => s,
                None if p.pid == 0 => String::new(),
                None => self.path_of(p.pid),
            };
            keep.insert(id, p.path.clone());
        }
        self.paths = keep;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_process_is_identified() {
        let all = Lister::default().snapshot().unwrap();
        assert!(all.len() > 20);
        let no_file = ["Idle", "System", "Secure System", "Registry", "Memory Compression", "vmmem"];
        for p in &all {
            assert!(!p.name.is_empty());
            assert!(!p.path.is_empty() || no_file.iter().any(|n| p.name.starts_with(n)), "{p:?}");
        }
        let me = all.iter().find(|p| p.pid == std::process::id()).unwrap();
        assert_eq!(me.path.to_lowercase(), std::env::current_exe().unwrap().to_string_lossy().to_lowercase());
        assert!((crate::now() - me.start).abs() < 3600 && me.mem > 100_000);
    }
}
