//! macOS system readers. Uses libproc/Mach/sysctl directly; never opens a network socket and needs no admin rights.

pub mod procs {
    use std::collections::HashMap;
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::mem::{size_of, zeroed};
    use std::path::Path;
    use std::sync::OnceLock;

    pub use crate::os::RawProc;

    #[repr(C)]
    #[derive(Default)]
    struct MachTimebaseInfo {
        numer: u32,
        denom: u32,
    }

    extern "C" {
        fn mach_timebase_info(info: *mut MachTimebaseInfo) -> c_int;
        fn proc_listallpids(buffer: *mut c_void, buffersize: c_int) -> c_int;
        fn proc_pidinfo(pid: c_int, flavor: c_int, arg: u64, buffer: *mut c_void, buffersize: c_int) -> c_int;
        fn proc_pidpath(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
        fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut c_void) -> c_int;
    }

    fn timebase() -> (u64, u64) {
        static TB: OnceLock<(u64, u64)> = OnceLock::new();
        *TB.get_or_init(|| unsafe {
            let mut info = MachTimebaseInfo::default();
            if mach_timebase_info(&mut info) == 0 && info.denom != 0 {
                (info.numer as u64, info.denom as u64)
            } else {
                (1, 1)
            }
        })
    }

    fn mach_to_100ns(ticks: u64) -> u64 {
        let (numer, denom) = timebase();
        ((ticks as u128).saturating_mul(numer as u128) / (denom as u128) / 100) as u64
    }

    pub(crate) fn list_pids() -> Vec<i32> {
        unsafe {
            let count = proc_listallpids(std::ptr::null_mut(), 0);
            if count <= 0 {
                return Vec::new();
            }
            let mut pids = vec![0i32; (count as usize) + 64];
            let got = proc_listallpids(pids.as_mut_ptr() as *mut c_void, (pids.len() * size_of::<i32>()) as c_int);
            if got <= 0 {
                return Vec::new();
            }
            pids.truncate(got as usize);
            pids.retain(|&p| p > 0);
            pids
        }
    }

    fn pid_path(pid: i32) -> String {
        let mut buf = [0u8; 4096];
        let n = unsafe { proc_pidpath(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
        if n <= 0 {
            return String::new();
        }
        String::from_utf8_lossy(&buf[..n as usize]).into_owned()
    }

    fn c_name(raw: &[c_char]) -> String {
        let len = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let bytes: Vec<u8> = raw[..len].iter().map(|&b| b as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    #[derive(Default)]
    pub struct Lister {
        paths: HashMap<(u32, i64), String>,
    }

    impl Lister {
        pub fn snapshot(&mut self) -> Result<Vec<RawProc>, String> {
            let pids = list_pids();
            let mut out = Vec::with_capacity(pids.len());
            let mut keep = HashMap::with_capacity(pids.len());
            for pid in pids {
                let mut info: libc::proc_taskallinfo = unsafe { zeroed() };
                let got = unsafe {
                    proc_pidinfo(
                        pid,
                        libc::PROC_PIDTASKALLINFO,
                        0,
                        &mut info as *mut _ as *mut c_void,
                        size_of::<libc::proc_taskallinfo>() as c_int,
                    )
                };
                if got < size_of::<libc::proc_taskallinfo>() as c_int {
                    continue;
                }
                let start = info.pbsd.pbi_start_tvsec as i64;
                let id = (pid as u32, start);
                let path = match self.paths.remove(&id) {
                    Some(p) => p,
                    None => pid_path(pid),
                };
                keep.insert(id, path.clone());

                let bsd_name = {
                    let n = c_name(&info.pbsd.pbi_name);
                    if n.is_empty() { c_name(&info.pbsd.pbi_comm) } else { n }
                };
                let name = if !path.is_empty() {
                    Path::new(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .filter(|n| !n.is_empty())
                        .unwrap_or(bsd_name)
                } else {
                    bsd_name
                };
                if name.is_empty() {
                    continue;
                }

                let cpu_time = mach_to_100ns(info.ptinfo.pti_total_user.saturating_add(info.ptinfo.pti_total_system));
                let mut mem = info.ptinfo.pti_resident_size;
                let mut io = 0u64;
                let mut ri: libc::rusage_info_v2 = unsafe { zeroed() };
                let rc = unsafe { proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, &mut ri as *mut _ as *mut c_void) };
                if rc == 0 {
                    if ri.ri_phys_footprint > 0 {
                        mem = ri.ri_phys_footprint;
                    }
                    io = ri.ri_diskio_bytesread.saturating_add(ri.ri_diskio_byteswritten);
                }
                out.push(RawProc { pid: pid as u32, name, path, start, cpu_time, mem, io });
            }
            self.paths = keep;
            let _ = CStr::from_bytes_with_nul;
            Ok(out)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn sees_current_process() {
            let all = Lister::default().snapshot().unwrap();
            assert!(all.len() > 5);
            let me = all.iter().find(|p| p.pid == std::process::id()).unwrap();
            assert!(!me.name.is_empty() && !me.path.is_empty());
            assert!(me.mem > 100_000);
        }
    }
}

pub mod system {
    use std::ffi::{c_char, c_int, c_void};
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;

    const HOST_CPU_LOAD_INFO: c_int = 3;
    const HOST_VM_INFO64: c_int = 4;

    #[repr(C)]
    #[derive(Default)]
    struct HostCpuLoadInfo {
        cpu_ticks: [u32; 4], // USER, SYSTEM, IDLE, NICE
    }

    #[repr(C)]
    #[derive(Default)]
    struct VmStatistics64 {
        free_count: u32,
        active_count: u32,
        inactive_count: u32,
        wire_count: u32,
        zero_fill_count: u64,
        reactivations: u64,
        pageins: u64,
        pageouts: u64,
        faults: u64,
        cow_faults: u64,
        lookups: u64,
        hits: u64,
        purges: u64,
        purgeable_count: u32,
        speculative_count: u32,
        decompressions: u64,
        compressions: u64,
        swapins: u64,
        swapouts: u64,
        compressor_page_count: u32,
        throttled_count: u32,
        external_page_count: u32,
        internal_page_count: u32,
        total_uncompressed_pages_in_compressor: u64,
    }

    extern "C" {
        fn mach_host_self() -> u32;
        fn host_page_size(host: u32, page_size: *mut usize) -> c_int;
        fn host_statistics(host: u32, flavor: c_int, info: *mut c_int, count: *mut u32) -> c_int;
        fn host_statistics64(host: u32, flavor: c_int, info: *mut c_int, count: *mut u32) -> c_int;
    }

    /// (used, total) memory in bytes.
    pub fn memory() -> (u64, u64) {
        unsafe {
            let mut total = 0u64;
            let mut len = size_of::<u64>();
            let key = b"hw.memsize\0";
            if libc::sysctlbyname(key.as_ptr() as *const c_char, &mut total as *mut _ as *mut c_void, &mut len, null_mut(), 0) != 0 {
                return (0, 0);
            }
            let host = mach_host_self();
            let mut page = 4096usize;
            let _ = host_page_size(host, &mut page);
            let mut vm = VmStatistics64::default();
            let mut count = (size_of::<VmStatistics64>() / size_of::<u32>()) as u32;
            if host_statistics64(host, HOST_VM_INFO64, &mut vm as *mut _ as *mut c_int, &mut count) != 0 {
                return (0, total);
            }
            let used_pages = vm.active_count as u64 + vm.wire_count as u64 + vm.compressor_page_count as u64;
            let used = used_pages.saturating_mul(page as u64).min(total);
            (used, total)
        }
    }

    /// (idle, all) processor time since start, summed over all cores, in 100 ns units.
    pub fn cpu_times() -> (u64, u64) {
        unsafe {
            let host = mach_host_self();
            let mut info = HostCpuLoadInfo::default();
            let mut count = 4u32;
            if host_statistics(host, HOST_CPU_LOAD_INFO, &mut info as *mut _ as *mut c_int, &mut count) != 0 {
                return (0, 0);
            }
            let clk = libc::sysconf(libc::_SC_CLK_TCK).max(1) as u64;
            let scale = 10_000_000 / clk;
            let idle = info.cpu_ticks[2] as u64;
            let all = info.cpu_ticks.iter().map(|&v| v as u64).sum::<u64>();
            (idle.saturating_mul(scale), all.saturating_mul(scale))
        }
    }

    /// For `/Applications/Foo.app/Contents/MacOS/foo`, returns `"Foo"`.
    pub fn description(path: &str) -> Option<String> {
        crate::apps::mac_bundle_name(path).map(|s| s.to_string())
    }

    pub fn local_offset() -> i64 {
        let _ = zeroed::<i32>;
        crate::os::unix::local_offset()
    }
}

pub mod gpu {
    pub use crate::os::GpuReading as Reading;

    pub struct Gpu {
        pub card_memory: f32,
    }

    impl Gpu {
        pub fn open() -> Option<Gpu> {
            None
        }

        pub fn read(&mut self) -> Reading {
            Reading::default()
        }
    }
}

pub mod net {
    use std::collections::HashSet;
    use std::net::IpAddr;
    use std::process::Command;

    pub use crate::os::is_public;

    fn parse_remote_ip(field: &str) -> Option<IpAddr> {
        let (_, remote) = field.split_once("->")?;
        let host = if let Some(rest) = remote.strip_prefix('[') {
            rest.split_once(']')?.0
        } else {
            remote.rsplit_once(':')?.0
        };
        host.parse().ok()
    }

    fn parse_lsof(text: &str) -> HashSet<u32> {
        let mut out = HashSet::new();
        let mut cur_pid: Option<u32> = None;
        for line in text.lines() {
            if let Some(p) = line.strip_prefix('p') {
                cur_pid = p.parse().ok();
            } else if let Some(n) = line.strip_prefix('n') {
                if let Some(pid) = cur_pid {
                    if parse_remote_ip(n).is_some_and(is_public) {
                        out.insert(pid);
                    }
                }
            }
        }
        out
    }

    /// Reads established TCP connections locally (`-nP` disables DNS and port lookups).
    pub fn online_pids() -> HashSet<u32> {
        let Ok(out) = Command::new("/usr/sbin/lsof")
            .args(["-nP", "-iTCP", "-sTCP:ESTABLISHED", "-F", "pn"])
            .output()
        else {
            return HashSet::new();
        };
        parse_lsof(&String::from_utf8_lossy(&out.stdout))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parses_lsof_public_connections() {
            let sample = "p100\nn192.168.1.5:50000->1.1.1.1:443\np200\nn127.0.0.1:8080->127.0.0.1:51000\np300\nn[fe80::1]:50000->[2606:4700::1111]:443\n";
            let pids = parse_lsof(sample);
            assert!(pids.contains(&100));
            assert!(!pids.contains(&200));
            assert!(pids.contains(&300));
        }
    }
}

pub mod front {
    use std::process::Command;

    /// Asks LaunchServices for the frontmost app's PID without Automation prompts.
    pub fn pid() -> Option<u32> {
        let out = Command::new("/usr/bin/lsappinfo").args(["info", "-only", "pid", "-app", "front"]).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        text.split('=').nth(1)?.trim().parse::<u32>().ok().filter(|&p| p > 0)
    }
}

pub mod services {
    use std::collections::HashMap;

    pub fn by_pid() -> HashMap<u32, Vec<(String, String)>> {
        HashMap::new()
    }
}

pub mod sign {
    use std::path::Path;
    use std::process::Command;

    pub use crate::os::Sign;

    /// Offline local signature verification via macOS `codesign` (never contacts Apple).
    pub fn check(path: &str) -> Sign {
        if path.is_empty() || !Path::new(path).exists() {
            return Sign::Unknown;
        }
        let Ok(verify) = Command::new("/usr/bin/codesign").args(["--verify", path]).output() else {
            return Sign::Unknown;
        };
        if !verify.status.success() {
            let err = String::from_utf8_lossy(&verify.stderr).to_lowercase();
            if err.contains("not signed at all") {
                return Sign::Unsigned;
            }
            if err.contains("invalid") || err.contains("modified") || err.contains("sealed") || err.contains("tampered") {
                return Sign::Broken;
            }
            return Sign::Unknown;
        }
        let Ok(desc) = Command::new("/usr/bin/codesign").args(["-d", "-vv", path]).output() else {
            return Sign::Unknown;
        };
        let err = String::from_utf8_lossy(&desc.stderr);
        if err.contains("Signature=adhoc") {
            Sign::Unsigned
        } else if err.contains("Authority=") || err.contains("TeamIdentifier=") {
            Sign::Signed
        } else {
            Sign::Unknown
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn verifies_macos_system_binary() {
            assert_eq!(check("/bin/ls"), Sign::Signed);
            assert_eq!(check("/no/such/file"), Sign::Unknown);
        }
    }
}

pub mod startup {
    use crate::os::StartupEntry;

    pub fn list() -> Vec<StartupEntry> {
        if let Some(dir) = crate::test_dir() {
            return crate::os::test_startup(&dir);
        }
        let mut out = Vec::new();
        if let Some(home) = crate::os::unix::home_dir() {
            out.extend(crate::startup::plist_entries(&home.join("Library/LaunchAgents"), "you"));
        }
        out.extend(crate::startup::plist_entries(std::path::Path::new("/Library/LaunchAgents"), "all users"));
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out
    }
}

pub mod shell {
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;

    pub use crate::os::unix::{is_running, only_one, OnlyOne};
    pub use crate::os::ICON;

    pub fn show_file(path: &str) {
        if !path.is_empty() {
            let _ = Command::new("open").args(["-R", path]).spawn();
        }
    }

    pub fn open_page(url: &'static str) {
        let _ = Command::new("open").arg(url).spawn();
    }

    pub fn open_task_manager() {
        let _ = Command::new("open").args(["-a", "Activity Monitor"]).spawn();
    }

    /// Opens Activity Monitor. It cannot be told which row to select, so the window copies the pid.
    pub fn open_process(pid: u32) {
        if let Some(dir) = crate::test_dir() {
            let _ = std::fs::write(dir.join("opened-process"), pid.to_string());
            return;
        }
        open_task_manager();
    }

    pub fn open_startup_settings() {
        if let Some(dir) = crate::test_dir() {
            let _ = std::fs::write(dir.join("opened-startup-settings"), "");
            return;
        }
        let ok = Command::new("open")
            .arg("x-apple.systempreferences:com.apple.LoginItems-Settings.extension")
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            // Older macOS: the old Accounts pane holds Login Items.
            let _ = Command::new("open").arg("/System/Library/PreferencePanes/Accounts.prefPane").spawn();
        }
    }

    pub fn notify(title: &str, body: &str, _key: &str) {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("display notification \"{}\" with title \"{}\"", esc(body), esc(title));
        let _ = Command::new("osascript").args(["-e", &script]).spawn();
    }

    fn plist_path() -> Option<PathBuf> {
        Some(crate::os::unix::home_dir()?.join("Library/LaunchAgents/dev.apmlabs.usual.plist"))
    }

    pub fn starts_with_os() -> bool {
        if let Some(dir) = crate::test_dir() {
            return dir.join("startup-on").exists();
        }
        plist_path().is_some_and(|p| p.exists())
    }

    pub fn set_starts_with_os(on: bool) -> Result<(), String> {
        if let Some(dir) = crate::test_dir() {
            let f = dir.join("startup-on");
            let r = if on { fs::write(f, "") } else { fs::remove_file(f).or(Ok(())) };
            return r.map_err(|e| e.to_string());
        }
        let path = plist_path().ok_or("could not find LaunchAgents folder")?;
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(crate::os::APP_BIN);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            let plist = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>dev.apmlabs.usual</string>\n  <key>ProgramArguments</key>\n  <array>\n    <string>{}</string>\n    <string>--background</string>\n  </array>\n  <key>RunAtLoad</key>\n  <true/>\n</dict>\n</plist>\n",
                esc(&exe.to_string_lossy())
            );
            fs::write(path, plist).map_err(|e| e.to_string())
        } else {
            match fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        }
    }

    pub fn icon(_path: &str) -> Option<Vec<u8>> {
        None
    }

    /// If login startup is already enabled, refreshes the LaunchAgent path after moving/upgrading.
    pub fn sync_startup_path() {
        if crate::test_dir().is_some() {
            return;
        }
        let Some(path) = plist_path() else { return };
        let Ok(cur) = fs::read_to_string(&path) else { return };
        let Ok(exe) = std::env::current_exe().map(|e| e.with_file_name(crate::os::APP_BIN)) else { return };
        if !cur.contains(&exe.to_string_lossy().to_string()) {
            let _ = set_starts_with_os(true);
        }
    }
}
