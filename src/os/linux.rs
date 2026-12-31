//! Linux system readers. Reads `/proc` and `/sys`; never opens a network socket and needs no root.

pub mod procs {
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;

    pub use crate::os::RawProc;

    pub(crate) fn clk_tck() -> u64 {
        unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64
    }

    fn page_size() -> u64 {
        unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64
    }

    fn boot_time() -> i64 {
        let Ok(text) = fs::read_to_string("/proc/stat") else { return 0 };
        text.lines()
            .find_map(|l| l.strip_prefix("btime ")?.trim().parse::<i64>().ok())
            .unwrap_or(0)
    }

    fn parse_stat(text: &str, clk: u64, page: u64, btime: i64) -> Option<(String, i64, u64, u64)> {
        let l = text.find('(')?;
        let r = text.rfind(')')?;
        let comm = text[l + 1..r].to_string();
        let fields: Vec<&str> = text.get(r + 2..)?.split_whitespace().collect();
        if fields.len() < 22 {
            return None;
        }
        let utime: u64 = fields[11].parse().ok()?;
        let stime: u64 = fields[12].parse().ok()?;
        let starttime: u64 = fields[19].parse().ok()?;
        let rss_pages: i64 = fields[21].parse().ok()?;
        let start = if btime > 0 { btime + (starttime / clk) as i64 } else { 0 };
        let cpu_time = (utime.saturating_add(stime)).saturating_mul(10_000_000) / clk;
        let mem = rss_pages.max(0) as u64 * page;
        Some((comm, start, cpu_time, mem))
    }

    fn read_io(pid: u32) -> u64 {
        let Ok(text) = fs::read_to_string(format!("/proc/{pid}/io")) else { return 0 };
        let mut total = 0u64;
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("read_bytes:").or_else(|| line.strip_prefix("write_bytes:")) {
                if let Ok(n) = v.trim().parse::<u64>() {
                    total = total.saturating_add(n);
                }
            }
        }
        total
    }

    fn read_exe(pid: u32) -> String {
        match fs::read_link(format!("/proc/{pid}/exe")) {
            Ok(p) => {
                let s = p.to_string_lossy();
                s.strip_suffix(" (deleted)").unwrap_or(&s).to_string()
            }
            Err(_) => String::new(),
        }
    }

    pub struct Lister {
        clk: u64,
        page: u64,
        btime: i64,
        paths: HashMap<(u32, i64), String>,
    }

    impl Default for Lister {
        fn default() -> Self {
            Lister {
                clk: clk_tck(),
                page: page_size(),
                btime: boot_time(),
                paths: HashMap::new(),
            }
        }
    }

    impl Lister {
        pub fn snapshot(&mut self) -> Result<Vec<RawProc>, String> {
            let rd = fs::read_dir("/proc").map_err(|e| format!("could not read /proc: {e}"))?;
            let mut out = Vec::with_capacity(256);
            let mut keep = HashMap::new();
            for entry in rd.flatten() {
                let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
                    continue;
                };
                let Ok(stat) = fs::read(format!("/proc/{pid}/stat")) else { continue };
                let text = String::from_utf8_lossy(&stat);
                let Some((comm, start, cpu_time, mem)) = parse_stat(&text, self.clk, self.page, self.btime) else {
                    continue;
                };
                let id = (pid, start);
                let path = match self.paths.remove(&id) {
                    Some(p) => p,
                    None => read_exe(pid),
                };
                keep.insert(id, path.clone());
                let name = if !path.is_empty() {
                    Path::new(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .filter(|n| !n.is_empty())
                        .unwrap_or(comm)
                } else {
                    comm
                };
                let io = read_io(pid);
                out.push(RawProc { pid, name, path, start, cpu_time, mem, io });
            }
            self.paths = keep;
            Ok(out)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parses_proc_stat_with_parens_in_name() {
            let line = "42 (Web Content (1)) S 1 42 42 0 -1 4194304 10 0 0 0 150 50 0 0 20 0 1 0 500 10000 1024 18446744073709551615";
            let (comm, start, cpu, mem) = parse_stat(line, 100, 4096, 1_700_000_000).unwrap();
            assert_eq!(comm, "Web Content (1)");
            assert_eq!(start, 1_700_000_005);
            assert_eq!(cpu, 200 * 100_000);
            assert_eq!(mem, 1024 * 4096);
        }

        #[test]
        fn sees_current_process() {
            let all = Lister::default().snapshot().unwrap();
            assert!(all.len() > 2);
            let me = all.iter().find(|p| p.pid == std::process::id()).unwrap();
            assert!(!me.name.is_empty() && !me.path.is_empty());
            assert!(me.mem > 100_000);
        }
    }
}

pub mod system {
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;
    use std::sync::OnceLock;

    /// (used, total) memory in bytes.
    pub fn memory() -> (u64, u64) {
        let Ok(text) = fs::read_to_string("/proc/meminfo") else { return (0, 0) };
        let mut total = 0u64;
        let mut avail = None;
        let mut free = 0u64;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else { continue };
            let Some(val) = parts.next().and_then(|v| v.parse::<u64>().ok()) else { continue };
            match key {
                "MemTotal:" => total = val * 1024,
                "MemAvailable:" => avail = Some(val * 1024),
                "MemFree:" => free = val * 1024,
                _ => {}
            }
        }
        let avail = avail.unwrap_or(free);
        (total.saturating_sub(avail), total)
    }

    /// (idle, all) processor time since start, summed over all cores, in 100 ns units.
    pub fn cpu_times() -> (u64, u64) {
        let Ok(text) = fs::read_to_string("/proc/stat") else { return (0, 0) };
        let Some(first) = text.lines().find(|l| l.starts_with("cpu ")) else { return (0, 0) };
        let nums: Vec<u64> = first.split_whitespace().skip(1).filter_map(|s| s.parse().ok()).collect();
        if nums.len() < 4 {
            return (0, 0);
        }
        let clk = super::procs::clk_tck();
        let idle = nums[3].saturating_add(nums.get(4).copied().unwrap_or(0));
        let all: u64 = nums.iter().copied().sum();
        (idle.saturating_mul(10_000_000) / clk, all.saturating_mul(10_000_000) / clk)
    }

    fn desktop_names() -> &'static HashMap<String, String> {
        static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
        NAMES.get_or_init(|| {
            let mut map = HashMap::new();
            let mut dirs = vec![std::path::PathBuf::from("/usr/share/applications")];
            if let Some(home) = crate::os::unix::home_dir() {
                dirs.push(home.join(".local/share/applications"));
            }
            for dir in dirs {
                let Ok(rd) = fs::read_dir(dir) else { continue };
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.extension().is_none_or(|e| e != "desktop") {
                        continue;
                    }
                    let Ok(text) = fs::read_to_string(&p) else { continue };
                    let (mut in_entry, mut name, mut exec) = (false, None, None);
                    for line in text.lines() {
                        let line = line.trim();
                        if line.starts_with('[') {
                            in_entry = line == "[Desktop Entry]";
                            continue;
                        }
                        if !in_entry {
                            continue;
                        }
                        if name.is_none() {
                            if let Some(v) = line.strip_prefix("Name=") {
                                name = Some(v.trim().to_string());
                            }
                        }
                        if exec.is_none() {
                            if let Some(v) = line.strip_prefix("Exec=") {
                                exec = Some(v.trim().to_string());
                            }
                        }
                    }
                    if let (Some(name), Some(exec)) = (name, exec) {
                        // Skip leading env assignments (`env FOO=1 bin`).
                        let bin = exec
                            .split_whitespace()
                            .find(|tok| *tok != "env" && !tok.contains('='))
                            .map(|tok| tok.trim_matches('"'));
                        if let Some(bin) = bin {
                            if let Some(base) = Path::new(bin).file_name().and_then(|s| s.to_str()) {
                                map.entry(base.to_lowercase()).or_insert(name);
                            }
                        }
                    }
                }
            }
            map
        })
    }

    pub fn description(path: &str) -> Option<String> {
        let base = Path::new(path).file_name()?.to_str()?.to_lowercase();
        desktop_names().get(&base).cloned()
    }

    pub fn local_offset() -> i64 {
        crate::os::unix::local_offset()
    }
}

pub mod gpu {
    use std::fs;
    use std::path::PathBuf;

    pub use crate::os::GpuReading as Reading;

    const MB: f64 = 1024.0 * 1024.0;

    pub struct Gpu {
        busy_path: Option<PathBuf>,
        vram_used_path: Option<PathBuf>,
        pub card_memory: f32,
    }

    fn read_num(p: &PathBuf) -> Option<u64> {
        fs::read_to_string(p).ok()?.trim().parse().ok()
    }

    impl Gpu {
        pub fn open() -> Option<Gpu> {
            let rd = fs::read_dir("/sys/class/drm").ok()?;
            let mut best: Option<Gpu> = None;
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with("card") || name.contains('-') {
                    continue;
                }
                let dev = entry.path().join("device");
                let busy = dev.join("gpu_busy_percent");
                let vram_used = dev.join("mem_info_vram_used");
                let vram_total = dev.join("mem_info_vram_total");
                let busy_path = busy.exists().then_some(busy);
                let vram_used_path = vram_used.exists().then_some(vram_used);
                if busy_path.is_none() && vram_used_path.is_none() {
                    continue;
                }
                let card_memory = read_num(&vram_total)
                    .map(|b| (b as f64 / MB) as f32)
                    .filter(|&mb| mb >= 900.0)
                    .unwrap_or(0.0);
                if best.as_ref().is_none_or(|b| card_memory > b.card_memory) {
                    best = Some(Gpu { busy_path, vram_used_path, card_memory });
                }
            }
            best
        }

        pub fn read(&mut self) -> Reading {
            let mut r = Reading::default();
            if let Some(p) = &self.busy_path {
                if let Some(v) = read_num(p) {
                    r.total = (v as f32).clamp(0.0, 100.0);
                }
            }
            if let Some(p) = &self.vram_used_path {
                if let Some(b) = read_num(p) {
                    r.memory_total = (b as f64 / MB) as f32;
                }
            }
            r
        }
    }
}

pub mod net {
    use std::collections::HashSet;
    use std::fs;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    pub use crate::os::is_public;

    fn parse_v4_hex(hex: &str) -> Option<Ipv4Addr> {
        let v = u32::from_str_radix(hex, 16).ok()?;
        Some(Ipv4Addr::from(v.to_ne_bytes()))
    }

    fn parse_v6_hex(hex: &str) -> Option<Ipv6Addr> {
        if hex.len() != 32 {
            return None;
        }
        let mut bytes = [0u8; 16];
        for i in 0..4 {
            let word = u32::from_str_radix(&hex[i * 8..(i + 1) * 8], 16).ok()?;
            bytes[i * 4..(i + 1) * 4].copy_from_slice(&word.to_ne_bytes());
        }
        Some(Ipv6Addr::from(bytes))
    }

    fn collect_inodes(text: &str, ipv6: bool, out: &mut HashSet<u64>) {
        for line in text.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 10 || cols[3] != "01" {
                continue; // 01 = TCP_ESTABLISHED
            }
            let Some((addr_hex, _)) = cols[2].split_once(':') else { continue };
            let ip: Option<IpAddr> = if ipv6 {
                parse_v6_hex(addr_hex).map(IpAddr::V6)
            } else {
                parse_v4_hex(addr_hex).map(IpAddr::V4)
            };
            if ip.is_some_and(is_public) {
                if let Ok(inode) = cols[9].parse::<u64>() {
                    if inode > 0 {
                        out.insert(inode);
                    }
                }
            }
        }
    }

    pub fn online_pids() -> HashSet<u32> {
        let mut inodes = HashSet::new();
        if let Ok(t) = fs::read_to_string("/proc/net/tcp") {
            collect_inodes(&t, false, &mut inodes);
        }
        if let Ok(t) = fs::read_to_string("/proc/net/tcp6") {
            collect_inodes(&t, true, &mut inodes);
        }
        let mut pids = HashSet::new();
        if inodes.is_empty() {
            return pids;
        }
        let Ok(rd) = fs::read_dir("/proc") else { return pids };
        for entry in rd.flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else { continue };
            for fd in fds.flatten() {
                if let Ok(target) = fs::read_link(fd.path()) {
                    let s = target.to_string_lossy();
                    if let Some(id) = s.strip_prefix("socket:[").and_then(|x| x.strip_suffix(']')).and_then(|x| x.parse::<u64>().ok()) {
                        if inodes.contains(&id) {
                            pids.insert(pid);
                            break;
                        }
                    }
                }
            }
        }
        pids
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn parses_proc_net_tcp_established_public_inodes() {
            // 01010101 = 1.1.1.1 (public), 0100007F = 127.0.0.1 (loopback on little-endian)
            let sample = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1234 01010101:01BB 01 00000000:00000000 00:00000000 00000000  1000        0 555111
   1: 0100007F:1234 0100007F:01BB 01 00000000:00000000 00:00000000 00000000  1000        0 555222
   2: 0100007F:1234 01010101:01BB 0A 00000000:00000000 00:00000000 00000000  1000        0 555333
";
            let mut out = HashSet::new();
            collect_inodes(sample, false, &mut out);
            assert!(out.contains(&555111));
            assert!(!out.contains(&555222));
            assert!(!out.contains(&555333));
        }
    }
}

pub mod front {
    use std::process::Command;

    pub fn pid() -> Option<u32> {
        std::env::var_os("DISPLAY")?;
        let out = Command::new("xprop").args(["-root", "_NET_ACTIVE_WINDOW"]).output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout);
        let wid = s.split('#').nth(1)?.split(',').next()?.trim();
        if wid.is_empty() || wid == "0x0" {
            return None;
        }
        let out = Command::new("xprop").args(["-id", wid, "_NET_WM_PID"]).output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout);
        s.split('=').nth(1)?.trim().parse().ok()
    }
}

pub mod services {
    use std::collections::HashMap;

    pub fn by_pid() -> HashMap<u32, Vec<(String, String)>> {
        HashMap::new()
    }
}

pub mod sign {
    pub use crate::os::Sign;

    /// Linux packages are verified at install time by the package manager rather than Authenticode.
    /// Flag binaries running directly out of temporary or Downloads folders as unsigned so those
    /// questions still work without false alarms on regular system or user binaries.
    pub fn check(path: &str) -> Sign {
        if path.is_empty() || !std::path::Path::new(path).exists() {
            return Sign::Unknown;
        }
        if crate::apps::runs_from_temp_or_downloads(path) {
            Sign::Unsigned
        } else {
            Sign::Unknown
        }
    }
}

pub mod startup {
    use crate::os::StartupEntry;

    pub fn list() -> Vec<StartupEntry> {
        if let Some(dir) = crate::test_dir() {
            return crate::os::test_startup(&dir);
        }
        let user = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| crate::os::unix::home_dir().map(|h| h.join(".config")))
            .unwrap_or_default();
        let mut out = crate::startup::desktop_entries_merged(
            &user.join("autostart"),
            std::path::Path::new("/etc/xdg/autostart"),
        );
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out
    }
}

pub mod shell {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    pub use crate::os::unix::{is_running, only_one, OnlyOne};
    pub use crate::os::ICON;

    pub fn show_file(path: &str) {
        if path.is_empty() {
            return;
        }
        let target = Path::new(path).parent().unwrap_or_else(|| Path::new(path));
        let _ = Command::new("xdg-open").arg(target).spawn();
    }

    pub fn open_page(url: &'static str) {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }

    pub fn open_task_manager() {
        for app in [
            "gnome-system-monitor",
            "plasma-systemmonitor",
            "ksysguard",
            "xfce4-taskmanager",
            "mate-system-monitor",
            "lxtask",
        ] {
            if Command::new(app).spawn().is_ok() {
                return;
            }
        }
    }

    /// Opens the installed system monitor. None of them can be told which row to select,
    /// so the window copies the pid for the person instead.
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
        for app in ["gnome-session-properties", "systemsettings", "xfce4-session-settings"] {
            if Command::new(app).spawn().is_ok() {
                return;
            }
        }
    }

    pub fn notify(title: &str, body: &str, _key: &str) {
        let _ = Command::new("notify-send").args(["--app-name=Usual", title, body]).spawn();
    }

    fn autostart_file() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| crate::os::unix::home_dir().map(|h| h.join(".config")))?;
        Some(base.join("autostart").join("usual.desktop"))
    }

    pub fn starts_with_os() -> bool {
        if let Some(dir) = crate::test_dir() {
            return dir.join("startup-on").exists();
        }
        autostart_file().is_some_and(|p| p.exists())
    }

    pub fn set_starts_with_os(on: bool) -> Result<(), String> {
        if let Some(dir) = crate::test_dir() {
            let f = dir.join("startup-on");
            let r = if on { fs::write(f, "") } else { fs::remove_file(f).or(Ok(())) };
            return r.map_err(|e| e.to_string());
        }
        let path = autostart_file().ok_or("could not find autostart folder")?;
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(crate::os::APP_BIN);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let content = format!(
                "[Desktop Entry]\nType=Application\nName=Usual\nComment=Shows which apps use more of your computer than usual\nExec=\"{}\" --background\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                exe.display()
            );
            fs::write(path, content).map_err(|e| e.to_string())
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

    /// If login startup is already enabled, refreshes the autostart `.desktop` path after moving/upgrading.
    pub fn sync_startup_path() {
        if crate::test_dir().is_some() {
            return;
        }
        let Some(path) = autostart_file() else { return };
        let Ok(cur) = fs::read_to_string(&path) else { return };
        let Ok(exe) = std::env::current_exe().map(|e| e.with_file_name(crate::os::APP_BIN)) else { return };
        if !cur.contains(&exe.to_string_lossy().to_string()) {
            let _ = set_starts_with_os(true);
        }
    }
}
