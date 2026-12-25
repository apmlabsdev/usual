//! Whole-PC numbers and the name a program gives itself.
use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;

/// (used, total) memory in bytes.
pub fn memory() -> (u64, u64) {
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        GlobalMemoryStatusEx(&mut m);
        (m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys)
    }
}

/// (idle, all) processor time since start, summed over all cores, in 100 ns units.
pub fn cpu_times() -> (u64, u64) {
    let v = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    unsafe {
        let mut t: [FILETIME; 3] = std::mem::zeroed();
        let [idle, kernel, user] = &mut t;
        GetSystemTimes(idle, kernel, user);
        (v(t[0]), v(t[1]) + v(t[2])) // kernel time includes idle time
    }
}

/// The description inside the file, such as "Google Chrome".
pub fn description(path: &str) -> Option<String> {
    let p = super::wide(path);
    unsafe {
        let n = GetFileVersionInfoSizeW(p.as_ptr(), null_mut());
        if n == 0 {
            return None;
        }
        let mut buf = vec![0u8; n as usize];
        if GetFileVersionInfoW(p.as_ptr(), 0, n, buf.as_mut_ptr() as *mut c_void) == 0 {
            return None;
        }
        let query = |q: &str| {
            let (mut ptr, mut len) = (null_mut::<c_void>(), 0u32);
            let ok = VerQueryValueW(buf.as_ptr() as *const c_void, super::wide(q).as_ptr(), &mut ptr, &mut len);
            (ok != 0 && len > 0 && !ptr.is_null()).then_some((ptr, len))
        };
        let (tr, len) = query("\\VarFileInfo\\Translation")?;
        if len < 4 {
            return None;
        }
        let t = tr as *const u16;
        let q = format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", *t, *t.add(1));
        let (s, len) = query(&q)?;
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(s as *const u16, len as usize));
        let s = s.split('\0').next()?.trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

/// Seconds to add to UTC for the person's local time.
pub fn local_offset() -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    unsafe {
        let mut z: TIME_ZONE_INFORMATION = std::mem::zeroed();
        let extra = match GetTimeZoneInformation(&mut z) {
            2 => z.DaylightBias,
            1 => z.StandardBias,
            _ => 0,
        };
        -((z.Bias + extra) as i64) * 60
    }
}
