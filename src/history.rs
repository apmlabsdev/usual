//! What is remembered, and the files it lives in.
//!
//! - `days/<day>.json`: for each app, how many minutes it spent at each level of use.
//! - `minutes/<day>.jsonl`: one line per minute, kept for 24 hours.
//! - `seen.json`: when each app was first seen, last seen and last in front.
//! - `now.json`: the latest reading.
//! - `answers.json`: the "It's fine" answers, written by the window and usual-ctl.
//!
//! No window titles, command lines or internet addresses.
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::os::Sign;

pub const DAY: i64 = 86_400;
pub const KEEP_DAYS: i64 = 14;
const FORGET_APP_AFTER: i64 = 90 * DAY;

/// CPU %, memory MB, files MB/s, graphics %, video memory MB. New ones go last: files written by
/// older versions have fewer numbers, and `padded` fills in the rest.
pub type Use = [f32; 5];
pub const CPU: usize = 0;
pub const MEM: usize = 1;
pub const IO: usize = 2;
pub const GPU: usize = 3;
pub const VMEM: usize = 4;
pub const ALL: [usize; 5] = [CPU, MEM, IO, GPU, VMEM];

/// Reads a list that may be shorter than it is now.
fn padded<'de, D: serde::Deserializer<'de>, T: Default + Deserialize<'de>, const N: usize>(d: D) -> Result<[T; N], D::Error> {
    let mut v = Vec::<T>::deserialize(d)?.into_iter();
    Ok(std::array::from_fn(|_| v.next().unwrap_or_default()))
}

/// One reading inside a map, where `padded` cannot be named directly.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
struct Padded(#[serde(deserialize_with = "padded")] Use);

/// Minutes counted by level. Each level is 25% above the one before, starting at 0.01.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Hist(BTreeMap<u8, u32>);

impl Hist {
    fn level(v: f32) -> u8 {
        if v.is_nan() || v <= 0.01 {
            0
        } else {
            (1.0 + (v / 0.01).ln() / 1.25f32.ln()).min(255.0) as u8
        }
    }

    fn value(level: u8) -> f32 {
        if level == 0 { 0.0 } else { 0.01 * 1.25f32.powf(level as f32 - 0.5) }
    }

    pub fn add(&mut self, v: f32) {
        *self.0.entry(Self::level(v)).or_default() += 1;
    }

    pub fn merge(&mut self, o: &Hist) {
        for (k, n) in &o.0 {
            *self.0.entry(*k).or_default() += n;
        }
    }

    pub fn count(&self) -> u32 {
        self.0.values().sum()
    }

    /// The level below which the share `q` of the minutes stayed.
    pub fn quantile(&self, q: f32) -> f32 {
        let want = (self.count() as f32 * q).ceil().max(1.0) as u32;
        let mut n = 0;
        for (k, c) in &self.0 {
            n += c;
            if n >= want {
                return Self::value(*k);
            }
        }
        0.0
    }

    /// Only the minutes at or above `v`.
    pub fn above(&self, v: f32) -> Hist {
        Hist(self.0.range(Self::level(v)..).map(|(k, n)| (*k, *n)).collect())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AppDay {
    #[serde(deserialize_with = "padded")]
    pub levels: [Hist; 5],
}

impl AppDay {
    pub fn minutes(&self) -> u32 {
        self.levels[CPU].count()
    }
}

pub type Day = HashMap<String, AppDay>;

#[derive(Clone, Debug, PartialEq)]
pub struct Minute {
    pub t: i64,
    /// Whole PC.
    pub total: Use,
    pub apps: Vec<(Arc<str>, Use)>,
}

impl Minute {
    pub fn get(&self, key: &str) -> Option<&Use> {
        self.apps.iter().find(|(k, _)| &**k == key).map(|(_, u)| u)
    }
}

#[derive(Serialize, Deserialize)]
struct MinuteLine {
    t: i64,
    #[serde(deserialize_with = "padded")]
    total: Use,
    apps: HashMap<String, Padded>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub first: i64,
    pub last: i64,
    /// Last time one of its windows was in front, 0 = never.
    pub front: i64,
    /// The name the program gives itself.
    pub label: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub start: i64,
    pub key: String,
    #[serde(deserialize_with = "padded")]
    pub usage: Use,
    /// Services inside, as people see them.
    pub services: Vec<String>,
    pub sign: Sign,
    /// Size and date of the file, so an answer about it ends when the file is replaced.
    pub stamp: String,
    /// Seen connected to the internet since it started.
    pub online: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Now {
    pub t: i64,
    /// Recorder version that wrote this file; empty for versions before 0.2.1.
    pub version: String,
    #[serde(deserialize_with = "padded")]
    pub total: Use,
    pub mem_total: f32,
    /// Memory of the largest graphics card in MB, 0 when it uses the memory of the PC.
    pub vmem_total: f32,
    /// True when this computer exposes graphics counters.
    pub gpu_available: bool,
    pub procs: Vec<Proc>,
}

/// True when `running` is an older semantic version than `ours` (empty = pre-0.2.1).
pub fn is_older_version(running: &str, ours: &str) -> bool {
    let parse = |s: &str| -> (u32, u32, u32) {
        let mut p = s.trim_start_matches('v').split('.').filter_map(|x| x.parse().ok());
        (p.next().unwrap_or(0), p.next().unwrap_or(0), p.next().unwrap_or(0))
    };
    parse(running) < parse(ours)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub asked_startup: bool,
    pub notify: bool,
    pub theme: ThemeChoice,
}

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        read(&dir.join("settings.json")).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        write(&dir.join("settings.json"), self)
    }
}

/// An app silenced from "Above usual" alerts, either forever (`until == 0`) or until a Unix time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mute {
    pub key: String,
    /// 0 means muted until removed; otherwise Unix seconds when snooze expires.
    pub until: i64,
    pub t: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    /// An app key, or a file path for the "this looks odd" reasons.
    pub about: String,
    pub reason: String,
    pub t: i64,
}

#[derive(Default)]
pub struct Store {
    pub dir: PathBuf,
    /// Seconds between local time and UTC, so "today" is the person's today.
    pub offset: i64,
    pub days: BTreeMap<i64, Day>,
    pub minutes: VecDeque<Minute>,
    pub seen: HashMap<String, Seen>,
    names: HashSet<Arc<str>>,
}

fn read<T: DeserializeOwned>(p: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

/// Writes next to the file, then swaps, so a crash never leaves half a file.
pub fn write<T: Serialize>(p: &Path, v: &T) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        fs::create_dir_all(d)?;
    }
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(v)?)?;
    fs::rename(&tmp, p)
}

fn numbered(dir: &Path) -> Vec<(i64, PathBuf)> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| Some((e.path().file_stem()?.to_str()?.parse().ok()?, e.path())))
        .collect()
}

impl Store {
    pub fn new(dir: PathBuf, offset: i64) -> Store {
        Store { dir, offset, ..Default::default() }
    }

    pub fn load(dir: PathBuf, offset: i64, now: i64) -> Store {
        let mut s = Store::new(dir, offset);
        let today = s.day_of(now);
        for (d, p) in numbered(&s.dir.join("days")) {
            if d <= today && d >= today - KEEP_DAYS {
                if let Some(day) = read(&p) {
                    s.days.insert(d, day);
                }
            }
        }
        let mut files = numbered(&s.dir.join("minutes"));
        files.sort();
        let mut all = Vec::new();
        for (_, p) in files {
            let text = String::from_utf8_lossy(&fs::read(p).unwrap_or_default()).into_owned();
            all.extend(text.lines().filter_map(|l| serde_json::from_str::<MinuteLine>(l).ok()));
        }
        all.retain(|m| m.t <= now && m.t > now - DAY);
        all.sort_by_key(|m| m.t);
        for m in all {
            let apps = m.apps.into_iter().map(|(k, u)| (s.intern(&k), u.0)).collect();
            s.minutes.push_back(Minute { t: m.t, total: m.total, apps });
        }
        s.seen = read(&s.dir.join("seen.json")).unwrap_or_default();
        s
    }

    fn intern(&mut self, k: &str) -> Arc<str> {
        if let Some(a) = self.names.get(k) {
            return a.clone();
        }
        let a: Arc<str> = k.into();
        self.names.insert(a.clone());
        a
    }

    pub fn day_of(&self, t: i64) -> i64 {
        (t + self.offset).div_euclid(DAY)
    }

    /// Adds one finished minute. `apps` holds every app that ran in it.
    pub fn add_minute(&mut self, t: i64, total: Use, apps: &HashMap<String, Use>) {
        let day = self.days.entry((t + self.offset).div_euclid(DAY)).or_default();
        for (k, u) in apps {
            let a = day.entry(k.clone()).or_default();
            for (h, v) in a.levels.iter_mut().zip(u) {
                h.add(*v);
            }
            let s = self.seen.entry(k.clone()).or_default();
            if s.first == 0 {
                s.first = t;
            }
            s.last = t;
        }
        let worth: Vec<_> = apps
            .iter()
            .filter(|(_, u)| u[CPU] >= 0.5 || u[MEM] >= 50.0 || u[IO] >= 1.0 || u[GPU] >= 1.0 || u[VMEM] >= 20.0)
            .map(|(k, u)| (k.clone(), *u))
            .collect();
        let apps = worth.into_iter().map(|(k, u)| (self.intern(&k), u)).collect();
        // The clock was moved back: what is "later" now would only confuse.
        self.minutes.retain(|m| m.t < t && m.t > t - DAY);
        self.minutes.push_back(Minute { t, total, apps });
    }

    /// Appends the newest minute to its file.
    pub fn save_minute(&self) -> std::io::Result<()> {
        let Some(m) = self.minutes.back() else { return Ok(()) };
        let dir = self.dir.join("minutes");
        fs::create_dir_all(&dir)?;
        let apps = m.apps.iter().map(|(k, u)| (k.to_string(), Padded(u.map(|v| (v * 100.0).round() / 100.0)))).collect();
        let mut line = serde_json::to_vec(&MinuteLine { t: m.t, total: m.total, apps })?;
        line.push(b'\n');
        let f = dir.join(format!("{}.jsonl", self.day_of(m.t)));
        fs::OpenOptions::new().create(true).append(true).open(f)?.write_all(&line)
    }

    /// Writes today and `seen.json`, and removes what is too old.
    pub fn save(&mut self, now: i64) -> std::io::Result<()> {
        let today = self.day_of(now);
        if let Some(d) = self.days.get(&today) {
            write(&self.dir.join("days").join(format!("{today}.json")), d)?;
        }
        if let Some(d) = self.days.get(&(today - 1)) {
            write(&self.dir.join("days").join(format!("{}.json", today - 1)), d)?;
        }
        self.days.retain(|d, _| *d >= today - KEEP_DAYS);
        for (d, p) in numbered(&self.dir.join("days")) {
            if d < today - KEEP_DAYS {
                let _ = fs::remove_file(p);
            }
        }
        for (d, p) in numbered(&self.dir.join("minutes")) {
            if d < today - 1 {
                let _ = fs::remove_file(p);
            }
        }
        self.seen.retain(|_, s| s.last > now - FORGET_APP_AFTER);
        self.save_seen()
    }

    pub fn save_seen(&self) -> std::io::Result<()> {
        write(&self.dir.join("seen.json"), &self.seen)
    }

    pub fn answers(&self) -> Vec<Answer> {
        read(&self.dir.join("answers.json")).unwrap_or_default()
    }

    pub fn answer(&self, about: &str, reason: &str, now: i64) -> std::io::Result<()> {
        let mut a = self.answers();
        a.retain(|x| !(x.about == about && x.reason == reason));
        a.push(Answer { about: about.into(), reason: reason.into(), t: now });
        write(&self.dir.join("answers.json"), &a)
    }

    /// Takes back the last "It's fine".
    pub fn unanswer(&self) -> std::io::Result<Option<Answer>> {
        let mut a = self.answers();
        let last = a.pop();
        write(&self.dir.join("answers.json"), &a)?;
        Ok(last)
    }

    /// Takes back one specific "It's fine" answer.
    pub fn unanswer_one(&self, about: &str, reason: &str) -> std::io::Result<bool> {
        let mut a = self.answers();
        let before = a.len();
        a.retain(|x| !(x.about == about && x.reason == reason));
        let removed = a.len() != before;
        if removed {
            write(&self.dir.join("answers.json"), &a)?;
        }
        Ok(removed)
    }

    /// Active app mutes/snoozes at `now`.
    pub fn mutes(&self, now: i64) -> Vec<Mute> {
        let mut m: Vec<Mute> = read(&self.dir.join("muted.json")).unwrap_or_default();
        m.retain(|x| x.until == 0 || x.until > now);
        m
    }

    pub fn mute(&self, key: &str, until: i64, now: i64) -> std::io::Result<()> {
        let mut m = self.mutes(now);
        m.retain(|x| x.key != key);
        m.push(Mute { key: key.into(), until, t: now });
        write(&self.dir.join("muted.json"), &m)
    }

    pub fn unmute(&self, key: &str, now: i64) -> std::io::Result<bool> {
        let mut m = self.mutes(now);
        let before = m.len();
        m.retain(|x| x.key != key);
        let removed = m.len() != before;
        write(&self.dir.join("muted.json"), &m)?;
        Ok(removed)
    }

    pub fn is_muted(&self, key: &str, now: i64) -> bool {
        self.mutes(now).iter().any(|x| x.key == key)
    }

    pub fn read_now(dir: &Path) -> Option<Now> {
        read(&dir.join("now.json"))
    }
}

/// Deletes everything this app remembers. Only its own file names, never the whole folder.
pub fn delete_history(dir: &Path) -> std::io::Result<()> {
    for (sub, ext) in [("days", "json"), ("minutes", "jsonl")] {
        for (_, p) in numbered(&dir.join(sub)) {
            if p.extension().is_some_and(|e| e == ext) {
                fs::remove_file(p)?;
            }
        }
    }
    for f in ["seen.json", "now.json", "answers.json", "signs.json", "muted.json"] {
        match fs::remove_file(dir.join(f)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("usual-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn apps(k: &str, u: Use) -> HashMap<String, Use> {
        HashMap::from([(k.to_string(), u)])
    }

    #[test]
    fn levels_stay_close_to_the_real_value() {
        let mut h = Hist::default();
        (0..90).for_each(|_| h.add(2.0));
        (0..10).for_each(|_| h.add(80.0));
        assert!((h.quantile(0.5) / 2.0 - 1.0).abs() < 0.13);
        assert!((h.quantile(0.95) / 80.0 - 1.0).abs() < 0.13);
        assert_eq!(h.above(10.0).count(), 10);
        assert!((Hist::value(Hist::level(60_000.0)) / 60_000.0 - 1.0).abs() < 0.13);
        h.add(f32::NAN);
        h.add(-1.0);
    }

    #[test]
    fn comes_back_the_same_from_disk() {
        let dir = tmp("roundtrip");
        let now = 1_800_000_000;
        let mut s = Store::new(dir.clone(), 7200);
        for i in 0..3 {
            s.add_minute(now + i * 60, [10.0, 8000.0, 0.0, 0.0, 0.0], &apps("a.exe", [5.0, 100.0, 0.0, 0.0, 0.0]));
            s.save_minute().unwrap();
        }
        s.save(now + 120).unwrap();
        let l = Store::load(dir.clone(), 7200, now + 130);
        assert_eq!(l.minutes, s.minutes);
        assert_eq!(l.days[&s.day_of(now)]["a.exe"].minutes(), 3);
        assert_eq!(l.seen["a.exe"].first, now);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn damaged_files_are_skipped() {
        let dir = tmp("damaged");
        let now = 1_800_000_000;
        let mut s = Store::new(dir.clone(), 0);
        s.add_minute(now, [0.0; 5], &apps("a.exe", [5.0, 100.0, 0.0, 0.0, 0.0]));
        s.save_minute().unwrap();
        s.save(now).unwrap();
        let day = s.day_of(now);
        let f = dir.join("minutes").join(format!("{day}.jsonl"));
        let mut b = fs::read(&f).unwrap();
        b.extend_from_slice(b"{\"t\":18000\xff");
        fs::write(&f, b).unwrap();
        fs::write(dir.join("days").join(format!("{}.json", day - 1)), "{half").unwrap();
        fs::write(dir.join("seen.json"), "").unwrap();
        fs::write(dir.join("answers.json"), "[").unwrap();
        let l = Store::load(dir.clone(), 0, now + 1);
        assert_eq!((l.minutes.len(), l.days.len(), l.seen.len(), l.answers().len()), (1, 1, 0, 0));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_files_from_before_video_memory() {
        let dir = tmp("older");
        for d in ["days", "minutes"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        fs::write(dir.join("days/20833.json"), r#"{"a.exe":{"levels":[{"9":30},{"40":30},{},{"0":30}]}}"#).unwrap();
        fs::write(dir.join("minutes/20833.jsonl"), "{\"t\":1799999940,\"total\":[1.0,2.0,3.0,4.0],\"apps\":{\"a.exe\":[5.0,6.0,7.0,8.0]}}\n").unwrap();
        fs::write(dir.join("now.json"), r#"{"t":1,"total":[1.0,2.0,3.0,4.0],"procs":[{"pid":4,"usage":[1.0,2.0,3.0,4.0]}]}"#).unwrap();
        let s = Store::load(dir.clone(), 0, 1_800_000_000);
        assert_eq!(s.days[&20833]["a.exe"].minutes(), 30);
        assert_eq!(s.minutes[0].apps[0].1, [5.0, 6.0, 7.0, 8.0, 0.0]);
        assert_eq!(Store::read_now(&dir).unwrap().procs[0].usage[GPU], 4.0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clock_moved_back() {
        let mut s = Store::new(PathBuf::new(), 0);
        let now = 1_800_000_000;
        s.add_minute(now, [0.0; 5], &apps("a.exe", [5.0, 100.0, 0.0, 0.0, 0.0]));
        s.add_minute(now - 3600, [0.0; 5], &apps("a.exe", [5.0, 100.0, 0.0, 0.0, 0.0]));
        assert_eq!(s.minutes.iter().map(|m| m.t).collect::<Vec<_>>(), [now - 3600]);
    }

    #[test]
    fn deleting_history_leaves_other_files_alone() {
        let dir = tmp("delete");
        let mut s = Store::new(dir.clone(), 0);
        s.add_minute(1_800_000_000, [0.0; 5], &apps("a.exe", [5.0, 100.0, 0.0, 0.0, 0.0]));
        s.save_minute().unwrap();
        s.save(1_800_000_000).unwrap();
        s.answer("a.exe", "new", 1).unwrap();
        fs::write(dir.join("notes.txt"), "mine").unwrap();
        delete_history(&dir).unwrap();
        let l = Store::load(dir.clone(), 0, 1_800_000_001);
        assert!(l.minutes.is_empty() && l.days.is_empty() && l.seen.is_empty() && l.answers().is_empty());
        assert!(dir.join("notes.txt").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn preserves_all_v010_history_and_settings_on_upgrade() {
        let dir = tmp("v010-upgrade");
        fs::create_dir_all(dir.join("days")).unwrap();
        fs::create_dir_all(dir.join("minutes")).unwrap();
        // Exact v0.1.0 file shapes (no gpu_available, no version, no notify/theme, no muted.json).
        let now = 1_800_000_000i64;
        let today = now.div_euclid(DAY);
        for d in 1..=3 {
            fs::write(
                dir.join("days").join(format!("{}.json", today - d)),
                r#"{"onedrive.exe":{"levels":[{"20":60},{"45":60},{},{"0":60},{"0":60}]}}"#,
            )
            .unwrap();
        }
        fs::write(
            dir.join("minutes").join(format!("{today}.jsonl")),
            format!("{{\"t\":{},\"total\":[50.0,8000.0,1.0,0.0,0.0],\"apps\":{{\"onedrive.exe\":[25.0,300.0,0.0,0.0,0.0]}}}}\n", now - 60),
        )
        .unwrap();
        fs::write(dir.join("seen.json"), r#"{"onedrive.exe":{"first":1799000000,"last":1799999940,"front":0,"label":"OneDrive"}}"#).unwrap();
        fs::write(dir.join("answers.json"), r#"[{"about":"node.exe","reason":"long-running","t":1799900000}]"#).unwrap();
        fs::write(dir.join("settings.json"), r#"{"asked_startup":true}"#).unwrap();
        fs::write(dir.join("now.json"), format!(r#"{{"t":{now},"total":[50.0,8000.0,1.0,0.0,0.0],"mem_total":16000.0,"vmem_total":0.0,"procs":[]}}"#)).unwrap();

        let store = Store::load(dir.clone(), 0, now);
        assert_eq!(store.days.len(), 3);
        assert_eq!(store.minutes.len(), 1);
        assert_eq!(store.seen["onedrive.exe"].label, "OneDrive");
        assert_eq!(store.answers().len(), 1);
        assert!(store.mutes(now).is_empty());

        let settings = Settings::load(&dir);
        assert!(settings.asked_startup && !settings.notify && settings.theme == ThemeChoice::System);

        let cur = Store::read_now(&dir).unwrap();
        assert_eq!(cur.version, "");
        assert!(is_older_version(&cur.version, "0.2.1"));
        assert!(is_older_version("0.1.0", "0.2.1"));
        assert!(!is_older_version("0.2.1", "0.2.1"));
        assert!(!is_older_version("0.3.0", "0.2.1"));

        fs::remove_dir_all(dir).unwrap();
    }
}
