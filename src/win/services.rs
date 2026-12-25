//! Which Windows services live in which process, so `svchost.exe` gets a real name.
use std::collections::HashMap;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Services::{
    CloseServiceHandle, EnumServicesStatusExW, OpenSCManagerW, ENUM_SERVICE_STATUS_PROCESSW,
    SC_ENUM_PROCESS_INFO, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_ACTIVE, SERVICE_WIN32,
};

/// pid -> (short name, name shown to people), sorted by short name.
pub fn by_pid() -> HashMap<u32, Vec<(String, String)>> {
    let mut out: HashMap<u32, Vec<(String, String)>> = HashMap::new();
    unsafe {
        let scm = OpenSCManagerW(null(), null(), SC_MANAGER_ENUMERATE_SERVICE);
        if scm.is_null() {
            return out;
        }
        let mut buf = vec![0u64; 32 * 1024]; // 256 KB, the most Windows returns at once
        let mut resume = 0u32;
        loop {
            let (mut needed, mut n) = (0u32, 0u32);
            let ok = EnumServicesStatusExW(
                scm,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                buf.as_mut_ptr() as *mut u8,
                (buf.len() * 8) as u32,
                &mut needed,
                &mut n,
                &mut resume,
                null_mut(),
            );
            let list = std::slice::from_raw_parts(
                buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW,
                n as usize,
            );
            for s in list {
                out.entry(s.ServiceStatusProcess.dwProcessId).or_default().push((
                    super::from_wide_ptr(s.lpServiceName),
                    super::from_wide_ptr(s.lpDisplayName),
                ));
            }
            if ok != 0 || n == 0 || resume == 0 {
                break;
            }
        }
        CloseServiceHandle(scm);
    }
    out.values_mut().for_each(|v| v.sort());
    out
}
