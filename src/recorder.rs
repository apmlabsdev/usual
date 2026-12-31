//! Measures every 5 seconds and keeps one average per minute. The only writer of the history.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::history::{self, Now, Proc, Store, Use, CPU, GPU, IO, MEM, VMEM};
use crate::os::{self, procs::RawProc, sign::Sign};
use crate::{apps, now};

pub const EVERY: Duration = Duration::from_secs(5);
const MB: f32 = 1024.0 * 1024.0;
/// Fewer samples than this do not make a minute (12 is normal).
const LEAST_SAMPLES: u32 = 6;

/// Small requests from the window and usual-ctl, left as empty files in the data folder.
pub mod ask {
    pub const WATCHING: &str = "watching";
    pub const STOP: &str = "stop";
    pub const CLEAR: &str = "clear";
    pub const FOCUS: &str = "focus";
    pub const OPEN_APP: &str = "open-app";
}

type Id = (u32, i64);

/// CPU time and bytes used since the last sample. A process id is only trusted together with its
/// start time, because Windows gives old ids to new processes.
fn since_last(prev: &HashMap<Id, (u64, u64)>, p: &RawProc, last_t: i64) -> (u64, u64) {
    match prev.get(&(p.pid, p.start)) {
        Some((cpu, io)) => (p.cpu_time.saturating_sub(*cpu), p.io.saturating_sub(*io)),
        None if p.start >= last_t && last_t > 0 => (p.cpu_time, p.io),
        None => (0, 0),
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Signed {
    size: u64,
    changed: u64,
    sign: Sign,
}

fn file_id(path: &str) -> Option<(u64, u64)> {
    let m = fs::metadata(path).ok()?;
    let t = m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    Some((m.len(), t))
}

/// Checks publishers one file at a time on a slow thread, and remembers the answers.
struct Signs {
    known: HashMap<String, Signed>,
    asked: HashSet<String>,
    ask: Sender<String>,
    answers: Receiver<(String, Signed)>,
    file: PathBuf,
}

impl Signs {
    fn start(dir: &Path) -> Signs {
        let file = dir.join("signs.json");
        let mut known: HashMap<String, Signed> =
            fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        known.retain(|p, s| file_id(p) == Some((s.size, s.changed)));
        let (ask, todo) = channel::<String>();
        let (done, answers) = channel();
        std::thread::spawn(move || {
            os::set_low_thread_priority();
            for path in todo {
                let Some((size, changed)) = file_id(&path) else { continue };
                let sign = os::sign::check(&path);
                if done.send((path, Signed { size, changed, sign })).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        Signs { known, asked: HashSet::new(), ask, answers, file }
    }

    /// `started`: the process is new, so its file may have been replaced since the last check.
    fn get(&mut self, path: &str, started: bool) -> (Sign, String) {
        let unknown = (Sign::Unknown, String::new());
        if path.is_empty() {
            return unknown;
        }
        if started && self.known.get(path).is_some_and(|s| file_id(path) != Some((s.size, s.changed))) {
            self.known.remove(path);
            self.asked.remove(path);
        }
        if let Some(s) = self.known.get(path) {
            return (s.sign, format!("{}-{}", s.size, s.changed));
        }
        if self.asked.insert(path.to_string()) {
            let _ = self.ask.send(path.to_string());
        }
        unknown
    }

    fn collect(&mut self) {
        let mut new = false;
        while let Ok((p, s)) = self.answers.try_recv() {
            // "Could not check" is asked again the next time the app starts.
            new |= s.sign != Sign::Unknown;
            self.known.insert(p, s);
        }
        if new {
            let keep: HashMap<_, _> = self.known.iter().filter(|(_, s)| s.sign != Sign::Unknown).collect();
            let _ = history::write(&self.file, &keep);
        }
    }
}

pub struct Recorder {
    pub store: Store,
    pub now: Now,
    lister: os::procs::Lister,
    gpu: Option<os::gpu::Gpu>,
    services: HashMap<u32, Vec<(String, String)>>,
    signs: Signs,
    online: HashSet<Id>,
    prev: HashMap<Id, (u64, u64)>,
    prev_times: (u64, u64),
    prev_at: Option<Instant>,
    prev_t: i64,
    samples: u32,
    sum: HashMap<String, Use>,
    sum_total: Use,
    minute: i64,
    saved: i64,
    /// Has finished a minute since it started.
    settled: bool,
}

impl Recorder {
    pub fn new(dir: PathBuf) -> Recorder {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::remove_file(dir.join(ask::STOP));
        let t = now();
        Recorder {
            signs: Signs::start(&dir),
            store: Store::load(dir, os::system::local_offset(), t),
            now: Now::default(),
            lister: Default::default(),
            gpu: os::gpu::Gpu::open(),
            services: HashMap::new(),
            online: HashSet::new(),
            prev: HashMap::new(),
            prev_times: (0, 0),
            prev_at: None,
            prev_t: 0,
            samples: 0,
            sum: HashMap::new(),
            sum_total: [0.0; 5],
            minute: t / 60,
            saved: t,
            settled: false,
        }
    }

    /// One sample. Returns true when it finished a minute.
    pub fn sample(&mut self) -> Result<bool, String> {
        let raw = self.lister.snapshot()?;
        let t = now();
        let at = Instant::now();
        let times = os::system::cpu_times();
        let secs = self.prev_at.map_or(0.0, |p| (at - p).as_secs_f32());
        // After sleep, or at the first sample, there is nothing to compare with.
        let compare = secs > 0.5 && secs < 60.0;
        let all_time = times.1.saturating_sub(self.prev_times.1).max(1) as f32;
        let gpu = self.gpu.as_mut().map(|g| g.read()).unwrap_or_default();
        for pid in os::net::online_pids() {
            if let Some(p) = raw.iter().find(|p| p.pid == pid) {
                self.online.insert((pid, p.start));
            }
        }
        if raw.iter().any(|p| p.name.eq_ignore_ascii_case("svchost.exe") && !self.services.contains_key(&p.pid)) || t / 60 != self.minute {
            self.services = os::services::by_pid();
        }
        self.signs.collect();

        let mut procs = Vec::with_capacity(raw.len());
        for p in &raw {
            if p.pid == 0 {
                continue; // "Idle" is the unused part of the processor
            }
            let (cpu, io) = if compare { since_last(&self.prev, p, self.prev_t) } else { (0, 0) };
            let mut usage: Use = [0.0; 5];
            usage[CPU] = (cpu as f32 / all_time * 100.0).min(100.0);
            usage[MEM] = p.mem as f32 / MB;
            usage[IO] = if compare { io as f32 / MB / secs } else { 0.0 };
            usage[GPU] = gpu.busy.get(&p.pid).copied().unwrap_or(0.0);
            usage[VMEM] = gpu.memory.get(&p.pid).copied().unwrap_or(0.0);
            let svc = self.services.get(&p.pid).filter(|_| p.name.eq_ignore_ascii_case("svchost.exe"));
            let short: Vec<String> = svc.into_iter().flatten().map(|s| service_base(&s.0)).collect();
            let (sign, stamp) = self.signs.get(&p.path, !self.prev.contains_key(&(p.pid, p.start)));
            procs.push(Proc {
                pid: p.pid,
                name: p.name.clone(),
                path: p.path.clone(),
                start: p.start,
                key: apps::key(&p.name, &p.path, &short),
                usage,
                services: svc.into_iter().flatten().map(|s| s.1.clone()).collect(),
                sign,
                stamp,
                online: self.online.contains(&(p.pid, p.start)),
            });
        }
        let ids: HashSet<Id> = raw.iter().map(|p| (p.pid, p.start)).collect();
        self.online.retain(|i| ids.contains(i));
        self.prev = raw.iter().map(|p| ((p.pid, p.start), (p.cpu_time, p.io))).collect();
        let idle = times.0.saturating_sub(self.prev_times.0) as f32;
        self.prev_times = times;
        self.prev_at = Some(at);
        self.prev_t = t;

        let mut new_names = false;
        for p in &procs {
            if !self.store.seen.get(&p.key).is_some_and(|s| !s.label.is_empty()) {
                let label = match p.services.as_slice() {
                    [] => os::system::description(&p.path).unwrap_or_else(|| p.name.clone()),
                    s => s.join(", "),
                };
                self.store.seen.entry(p.key.clone()).or_insert_with(|| history::Seen { first: t, last: t, ..Default::default() }).label = label;
                new_names = true;
            }
        }
        if let Some(p) = os::front::pid().and_then(|pid| procs.iter().find(|p| p.pid == pid)) {
            if let Some(s) = self.store.seen.get_mut(&p.key) {
                s.front = t;
            }
        }

        if new_names {
            let _ = self.store.save_seen(); // the window shows these names
        }

        let (used, total) = os::system::memory();
        let io_total = procs.iter().map(|p| p.usage[IO]).sum();
        self.now = Now {
            t,
            version: env!("CARGO_PKG_VERSION").into(),
            total: [
                if compare { (100.0 - idle / all_time * 100.0).clamp(0.0, 100.0) } else { 0.0 },
                used as f32 / MB,
                io_total,
                gpu.total,
                gpu.memory_total,
            ],
            mem_total: total as f32 / MB,
            vmem_total: self.gpu.as_ref().map_or(0.0, |g| g.card_memory),
            gpu_available: self.gpu.is_some(),
            procs,
        };

        let mut done = false;
        if !compare {
            self.start_minute(t);
        } else {
            if t / 60 != self.minute {
                done = self.finish_minute(t);
            }
            self.samples += 1;
            for p in &self.now.procs {
                let s = self.sum.entry(p.key.clone()).or_default();
                s.iter_mut().zip(&p.usage).for_each(|(s, v)| *s += v);
            }
            self.sum_total.iter_mut().zip(&self.now.total).for_each(|(s, v)| *s += v);
        }
        // In the first minute every reading is written, so the first numbers appear at once.
        self.settled |= done;
        if done || !self.settled || self.watched() {
            history::write(&self.store.dir.join("now.json"), &self.now).map_err(|e| e.to_string())?;
        }
        Ok(done)
    }

    fn start_minute(&mut self, t: i64) {
        self.minute = t / 60;
        self.samples = 0;
        self.sum.clear();
        self.sum_total = [0.0; 5];
    }

    fn finish_minute(&mut self, t: i64) -> bool {
        let n = self.samples as f32;
        let end = (self.minute + 1) * 60;
        let ok = self.samples >= LEAST_SAMPLES;
        if ok {
            let apps: HashMap<String, Use> = self.sum.drain().map(|(k, u)| (k, u.map(|v| v / n))).collect();
            self.store.offset = os::system::local_offset();
            self.store.add_minute(end, self.sum_total.map(|v| v / n), &apps);
            let _ = self.store.save_minute();
            if (t - self.saved).abs() >= 300 {
                self.save();
            }
        }
        self.start_minute(t);
        ok
    }

    pub fn save(&mut self) {
        self.saved = now();
        let _ = self.store.save(self.saved);
    }

    /// Is a window open? It touches this file while it is.
    fn watched(&self) -> bool {
        fs::metadata(self.store.dir.join(ask::WATCHING))
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().unwrap_or_default() < Duration::from_secs(15))
    }

    /// Handles requests left in the data folder. Returns false when asked to stop.
    pub fn requests(&mut self) -> bool {
        let dir = self.store.dir.clone();
        if dir.join(ask::CLEAR).exists() {
            let _ = history::delete_history(&dir);
            self.store = Store::new(dir.clone(), self.store.offset);
            self.signs.known.clear();
            self.signs.asked.clear();
            self.settled = false;
            self.start_minute(now());
            let _ = fs::remove_file(dir.join(ask::CLEAR));
        }
        if dir.join(ask::STOP).exists() {
            let _ = fs::remove_file(dir.join(ask::STOP));
            return false;
        }
        true
    }
}

/// `CDPUserSvc_4a1f2` -> `CDPUserSvc`: per-person services get a new ending at every sign-in.
fn service_base(name: &str) -> String {
    match name.rsplit_once('_') {
        Some((base, end)) if end.len() >= 4 && end.chars().all(|c| c.is_ascii_hexdigit()) => base.into(),
        _ => name.into(),
    }
}

/// Leaves a request for the running recorder.
pub fn leave(dir: &Path, what: &str) -> Result<(), String> {
    fs::create_dir_all(dir).and_then(|_| fs::write(dir.join(what), "")).map_err(|e| e.to_string())
}

/// A unique temp name beside `open-app`, so writing and taking never see half a value.
fn open_app_tmp(dir: &Path, tag: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    dir.join(format!("{}.{tag}{}-{n}", ask::OPEN_APP, std::process::id()))
}

/// Asks the window to open on this app. A file, because the window is another process.
pub fn request_open_app(dir: &Path, key: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = open_app_tmp(dir, "write");
    fs::write(&tmp, key)?;
    if let Err(e) = fs::rename(&tmp, dir.join(ask::OPEN_APP)) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// The app a notification asked to open, read once. Claiming the file by renaming it first
/// means a half-written request is never read, and an unreadable one is still removed.
pub fn take_open_app(dir: &Path) -> Option<String> {
    let claimed = open_app_tmp(dir, "read");
    if fs::rename(dir.join(ask::OPEN_APP), &claimed).is_err() {
        return None;
    }
    let key = fs::read_to_string(&claimed).ok();
    let _ = fs::remove_file(&claimed);
    let key = key?;
    let key = key.trim();
    (!key.is_empty()).then(|| key.to_string())
}

/// Deletes all history, through the recorder when it runs, so it does not write it back.
pub fn clear(dir: &Path) -> Result<(), String> {
    if !os::shell::is_running("recorder") {
        return history::delete_history(dir).map_err(|e| e.to_string());
    }
    leave(dir, ask::CLEAR)?;
    for _ in 0..80 {
        std::thread::sleep(Duration::from_millis(100));
        if !dir.join(ask::CLEAR).exists() {
            return Ok(());
        }
    }
    Err("the recorder did not answer".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reused_pid_starts_from_zero() {
        let prev = HashMap::from([((7, 100), (5_000, 900))]);
        let p = |start, cpu_time, io| RawProc { pid: 7, start, cpu_time, io, ..Default::default() };
        assert_eq!(since_last(&prev, &p(100, 5_500, 1_000), 200), (500, 100));
        assert_eq!(since_last(&prev, &p(201, 40, 3), 200), (40, 3)); // new program, same id
        assert_eq!(since_last(&prev, &p(100, 4_000, 0), 200), (0, 0)); // never negative
        assert_eq!(since_last(&HashMap::new(), &p(100, 9_999_999, 9), 200), (0, 0)); // older than us
    }

    #[test]
    fn an_open_app_request_is_taken_once() {
        let dir = history::tests::tmp("open-app");
        assert_eq!(take_open_app(&dir), None);
        request_open_app(&dir, "chrome.exe").unwrap();
        assert_eq!(take_open_app(&dir).as_deref(), Some("chrome.exe"));
        assert_eq!(take_open_app(&dir), None);
        request_open_app(&dir, "").unwrap();
        assert_eq!(take_open_app(&dir), None);
        // A newer request replaces an older one.
        request_open_app(&dir, "old.exe").unwrap();
        request_open_app(&dir, "new.exe").unwrap();
        assert_eq!(take_open_app(&dir).as_deref(), Some("new.exe"));
        // An unreadable request is still taken away, not retried forever.
        fs::write(dir.join(ask::OPEN_APP), [0xff, 0xfe]).unwrap();
        assert_eq!(take_open_app(&dir), None);
        assert!(!dir.join(ask::OPEN_APP).exists());
        let leftovers: Vec<_> = fs::read_dir(&dir).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("open-app"))
            .map(|e| e.file_name())
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn per_person_services_keep_their_name() {
        assert_eq!(service_base("CDPUserSvc_4a1f2"), "CDPUserSvc");
        assert_eq!(service_base("Dnscache"), "Dnscache");
        assert_eq!(service_base("My_Service"), "My_Service");
    }

    #[test]
    fn records_this_pc() {
        let dir = history::tests::tmp("recorder");
        let mut r = Recorder::new(dir.clone());
        assert!(!r.sample().unwrap());
        // Keep one core busy for a second.
        let end = Instant::now() + Duration::from_millis(1200);
        let mut acc = 1u64;
        while Instant::now() < end {
            acc = std::hint::black_box(acc.wrapping_mul(6364136223846793005).wrapping_add(1));
        }
        r.sample().unwrap();
        let me = r.now.procs.iter().find(|p| p.pid == std::process::id()).unwrap();
        let core = 100.0 / std::thread::available_parallelism().unwrap().get() as f32;
        assert!(me.usage[CPU] > 0.2 && me.usage[CPU] < core * 8.0, "{} of {core}", me.usage[CPU]);
        assert!(r.now.total[CPU] > 0.0 && r.now.total[MEM] > 100.0 && r.now.mem_total > r.now.total[MEM]);
        assert!(dir.join("now.json").exists());
        leave(&dir, ask::STOP).unwrap();
        assert!(!r.requests() && r.requests());
        fs::remove_dir_all(dir).unwrap();
    }
}
