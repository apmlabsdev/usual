//! "Worth a look": friendly questions about apps that seem odd or forgotten. Never a verdict.
use std::collections::{HashMap, HashSet};

use crate::apps;
use crate::history::{Answer, Minute, Now, Proc, Store, Use, CPU, DAY, IO, MEM, VMEM};
use crate::os::{self, Sign};
use crate::usual::{days_learned, limits};

pub const MOST_AT_ONCE: usize = 3;
const HOUR: i64 = 3600;

/// The most important first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    Changed,
    WindowsName,
    TempUnsigned,
    UnsignedOnline,
    Growing,
    LongRunning,
    Background,
    New,
}

impl Reason {
    pub fn id(self) -> &'static str {
        match self {
            Reason::Changed => "changed",
            Reason::WindowsName => "windows-name",
            Reason::TempUnsigned => "temp-unsigned",
            Reason::UnsignedOnline => "unsigned-online",
            Reason::Growing => "growing",
            Reason::LongRunning => "long-running",
            Reason::Background => "background",
            Reason::New => "new",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    pub reason: Reason,
    pub key: String,
    pub path: String,
    /// What an "It's fine" is remembered under: the exact file, or the app.
    pub about: String,
    /// Follows the app's name: "has been running for 3 days and uses 1.2 GB. Still need it?"
    pub text: String,
    pub todo: String,
}

fn close_hint() -> String {
    format!("If you don't need it, close it from its own menu or in {}.", os::TASK_MANAGER_NAME)
}
const KNOW: &str = "If you installed it, answer It's fine. If not, look up its name before you keep it.";

pub fn size(mb: f32) -> String {
    if mb >= 1000.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") }
}

fn use_text(u: &Use) -> String {
    if u[CPU] >= limits::FLOOR[CPU] && u[MEM] < 1000.0 {
        format!("{:.0}% of the processor", u[CPU])
    } else if u[MEM] >= limits::FLOOR[MEM] {
        size(u[MEM])
    } else if u[IO] >= limits::FLOOR[IO] {
        format!("{:.0} MB/s of files", u[IO])
    } else if u[VMEM] >= limits::FLOOR[VMEM] {
        format!("{} of video memory", size(u[VMEM]))
    } else {
        size(u[MEM])
    }
}

/// Average over the last `secs`, only when the app was there most of that time.
fn average(store: &Store, key: &str, secs: i64, now: i64) -> Option<Use> {
    let (mut n, mut sum) = (0f32, [0f32; 5]);
    for m in store.minutes.iter().filter(|m| m.t >= now - secs) {
        if let Some(u) = m.get(key) {
            n += 1.0;
            sum.iter_mut().zip(u).for_each(|(s, v)| *s += v);
        }
    }
    (n >= secs as f32 / 60.0 * 0.6).then(|| sum.map(|s| s / n))
}

/// (before, now) in MB when memory went up hour after hour for at least four hours.
fn growing(store: &Store, key: &str, now: i64) -> Option<(f32, f32)> {
    let mut hours: Vec<f32> = Vec::new(); // newest first
    for h in 0..12 {
        let (to, from) = (now - h * HOUR, now - (h + 1) * HOUR);
        let v: Vec<f32> = store.minutes.iter()
            .filter(|m: &&Minute| m.t > from && m.t <= to)
            .filter_map(|m| m.get(key).map(|u| u[MEM]))
            .collect();
        if v.len() < 30 {
            break;
        }
        let avg = v.iter().sum::<f32>() / v.len() as f32;
        // Going back in time it must get clearly smaller at every step.
        if hours.last().is_some_and(|later| avg > later * 0.97) {
            break;
        }
        hours.push(avg);
    }
    let (last, first) = (*hours.first()?, *hours.last()?);
    (hours.len() >= 4 && last >= first * 2.0 && last - first >= 500.0).then_some((first, last))
}

/// Ran on at least 80% of the days before `start`, so running all the time is normal for it.
fn always_runs(store: &Store, key: &str, start: i64) -> bool {
    let before: Vec<_> = store.days.range(..store.day_of(start)).collect();
    let with = before.iter().filter(|(_, d)| d.contains_key(key)).count();
    !before.is_empty() && with * 10 >= before.len() * 8
}

/// The person just opened this app, maybe from Downloads: no need to ask about it.
fn is_us(path: &str) -> bool {
    std::env::current_exe().is_ok_and(|e| {
        [os::APP_BIN, os::CTL_BIN]
            .iter()
            .any(|n| e.with_file_name(n).to_string_lossy().eq_ignore_ascii_case(path))
    })
}

fn file_advice(p: &Proc) -> Option<(Reason, String, String)> {
    if p.path.is_empty() || is_us(&p.path) {
        return None;
    }
    if p.sign == Sign::Broken {
        return Some((Reason::Changed, "looks odd: its file was changed after its publisher signed it.".into(),
            "Installing it again from its official page puts the original file back.".into()));
    }
    // The stamp comes with the publisher check, seconds later; an answer needs it.
    if !p.stamp.is_empty() && apps::borrows_windows_name(&p.name, &p.path) {
        return Some((Reason::WindowsName, "looks odd: it has the name of a Windows program, but Windows keeps that file somewhere else.".into(), KNOW.into()));
    }
    if p.sign != Sign::Unsigned {
        return None;
    }
    if apps::runs_from_temp_or_downloads(&p.path) {
        let l = p.path.to_lowercase();
        let place = if l.contains("\\downloads\\") || l.contains("/downloads/") { "your Downloads folder" } else { "a folder for temporary files" };
        return Some((Reason::TempUnsigned, format!("looks odd: it runs from {place} and has no verified publisher."), KNOW.into()));
    }
    p.online.then(|| (Reason::UnsignedOnline,
        "has no verified publisher and has been connected to the internet. Do you know it?".into(), KNOW.into()))
}

fn app_advice(store: &Store, key: &str, procs: &[&Proc], now: i64) -> Option<(Reason, String, String)> {
    let hour = average(store, key, HOUR, now);
    let heavy = |u: &Use| u[CPU] >= limits::FLOOR[CPU] || u[MEM] >= limits::FLOOR[MEM];
    if let Some((a, b)) = growing(store, key, now) {
        return Some((Reason::Growing, format!("keeps growing: {} a few hours ago, {} now.", size(a), size(b)),
            "Closing and opening it again usually gives the memory back.".into()));
    }
    if let Some(u) = hour.filter(heavy) {
        // Only the parts that are that old count: a new, busy one must not make an old, idle one look bad.
        let old: Vec<&&Proc> = procs.iter().filter(|p| p.start > 0 && now - p.start >= 3 * DAY).collect();
        let mut sum: Use = [0.0; 5];
        if old.len() == procs.len() {
            sum = u;
        } else {
            // One reading of the processor says little, so next to newer parts only memory counts.
            sum[MEM] = old.iter().map(|p| p.usage[MEM]).sum();
        }
        if let Some(main) = old.iter().max_by(|a, b| a.usage[MEM].total_cmp(&b.usage[MEM])).filter(|_| heavy(&sum)) {
            if !always_runs(store, key, main.start) {
                let days = (now - main.start) / DAY;
                return Some((Reason::LongRunning, format!("has been running for {days} days and uses {}. Still need it?", use_text(&sum)), close_hint()));
            }
        }
        let front = store.seen.get(key).map_or(0, |s| s.front);
        if front > 0 && now - front >= 3 * HOUR && (u[MEM] >= 2048.0 || u[CPU] >= limits::FLOOR[CPU]) {
            let hours = (now - front) / HOUR;
            return Some((Reason::Background, format!("still uses {} in the background. You last had it open in front {hours} hours ago.", use_text(&u)), close_hint()));
        }
    }
    let first = store.seen.get(key).map_or(0, |s| s.first);
    if first > now - DAY && first > 0 && days_learned(store, now) >= limits::DAYS {
        if let Some(u) = average(store, key, 600, now).filter(heavy) {
            return Some((Reason::New, format!("is new here since today and uses {}.", use_text(&u)), KNOW.into()));
        }
    }
    None
}

pub fn advice(store: &Store, state: &Now, answers: &[Answer], now: i64) -> Vec<Advice> {
    let fine: HashSet<(&str, &str)> = answers.iter().map(|a| (a.about.as_str(), a.reason.as_str())).collect();
    let mut out: Vec<Advice> = Vec::new();
    let mut by_app: HashMap<&str, Vec<&Proc>> = HashMap::new();
    for p in &state.procs {
        by_app.entry(&p.key).or_default().push(p);
    }
    let mut keys: Vec<_> = by_app.keys().copied().collect();
    keys.sort();
    for key in keys {
        let procs = &by_app[key];
        let mut found: Vec<Advice> = procs.iter()
            .filter_map(|p| file_advice(p).map(|(reason, text, todo)| Advice {
                reason, key: key.into(), path: p.path.clone(), about: format!("{}|{}", p.path.to_lowercase(), p.stamp), text, todo,
            }))
            .filter(|a| !fine.contains(&(a.about.as_str(), a.reason.id())))
            .collect();
        // Core OS daemons run for days and in the background; that is their job.
        let first = procs[0];
        let system = apps::in_system_folder(&first.path);
        if !system {
            if let Some((reason, text, todo)) = app_advice(store, key, procs, now) {
                if !fine.contains(&(key, reason.id())) {
                    found.push(Advice { reason, key: key.into(), path: first.path.clone(), about: key.into(), text, todo });
                }
            }
        }
        out.extend(found.into_iter().min_by_key(|a| a.reason));
    }
    out.sort_by_key(|a| a.reason);
    out.truncate(MOST_AT_ONCE);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usual::tests::{past, recent, NOW};

    const QUIET: Use = [1.0, 300.0, 0.0, 0.0, 0.0];

    fn proc(key: &str, path: &str) -> Proc {
        Proc { pid: 1, name: os::path_file_name(path).unwrap_or(key).into(), path: path.into(), start: NOW - 600,
            key: key.into(), sign: Sign::Signed, stamp: "1-1".into(), ..Default::default() }
    }
    fn state(p: Vec<Proc>) -> Now {
        Now { t: NOW, procs: p, ..Default::default() }
    }
    /// The only reason found, and nothing after "It's fine".
    fn one(s: &Store, p: Proc) -> (Reason, String) {
        let n = state(vec![p]);
        let a = advice(s, &n, &[], NOW);
        assert_eq!(a.len(), 1, "{a:?}");
        let fine = Answer { about: a[0].about.clone(), reason: a[0].reason.id().into(), t: NOW };
        assert!(advice(s, &n, &[fine], NOW).is_empty());
        (a[0].reason, a[0].text.clone())
    }

    #[test]
    fn odd_files() {
        let s = past(0, &[]);
        let base = proc("x.exe", "C:\\Apps\\x.exe");
        assert_eq!(one(&s, Proc { sign: Sign::Broken, ..base.clone() }).0, Reason::Changed);
        assert_eq!(one(&s, proc("svchost.exe|x", "C:\\Users\\a\\svchost.exe")).0, Reason::WindowsName);
        let t = one(&s, Proc { sign: Sign::Unsigned, ..proc("x.exe", "C:\\Users\\a\\Downloads\\x.exe") });
        assert!(t.0 == Reason::TempUnsigned && t.1.contains("Downloads"));
        assert_eq!(one(&s, Proc { sign: Sign::Unsigned, online: true, ..base.clone() }).0, Reason::UnsignedOnline);
        // Unsigned alone, online alone, or not checked: nothing to say.
        for p in [Proc { sign: Sign::Unsigned, ..base.clone() }, Proc { online: true, ..base.clone() },
            Proc { sign: Sign::Unknown, online: true, ..base }] {
            assert!(advice(&s, &state(vec![p]), &[], NOW).is_empty());
        }
    }

    #[test]
    fn a_replaced_file_is_asked_about_again() {
        let s = past(0, &[]);
        let p = Proc { sign: Sign::Unsigned, stamp: "10-1".into(), ..proc("x.exe", "C:\\Users\\a\\Downloads\\x.exe") };
        let a = advice(&s, &state(vec![p.clone()]), &[], NOW);
        let fine = [Answer { about: a[0].about.clone(), reason: a[0].reason.id().into(), t: NOW }];
        assert!(advice(&s, &state(vec![p.clone()]), &fine, NOW).is_empty());
        assert_eq!(advice(&s, &state(vec![Proc { stamp: "11-2".into(), ..p }]), &fine, NOW).len(), 1);
    }

    #[test]
    fn does_not_ask_about_itself() {
        let own = std::env::current_exe().unwrap().with_file_name(os::APP_BIN);
        let p = Proc { sign: Sign::Unsigned, online: true, ..proc(os::APP_BIN, &own.to_string_lossy()) };
        assert!(advice(&past(0, &[]), &state(vec![p]), &[], NOW).is_empty());
        // Another file that calls itself usual gets no such trust.
        let p = Proc { sign: Sign::Unsigned, online: true, ..proc("usual.exe", "C:\\x\\usual.exe") };
        assert_eq!(one(&past(0, &[]), p).0, Reason::UnsignedOnline);
    }

    #[test]
    fn running_for_days() {
        let node = Proc { start: NOW - 3 * DAY - 60, usage: [1.0, 1229.0, 0.0, 0.0, 0.0], ..proc("node.exe", "C:\\node\\node.exe") };
        let mut s = past(0, &[]);
        recent(&mut s, 60, 20.0, &[("node.exe", [1.0, 1229.0, 0.0, 0.0, 0.0])]);
        assert_eq!(one(&s, node.clone()), (Reason::LongRunning, "has been running for 3 days and uses 1.2 GB. Still need it?".into()));
        // The old one does nothing and the busy one is from today: nothing to ask.
        let idle = Proc { usage: [0.0, 20.0, 0.0, 0.0, 0.0], ..node.clone() };
        let idle = Proc { usage: [6.0, 20.0, 0.0, 0.0, 0.0], ..idle }; // a short spike changes nothing
        let busy = Proc { start: NOW - 600, ..node.clone() };
        assert!(advice(&s, &state(vec![idle, busy]), &[], NOW).is_empty());
        // Something that runs here every day is not a surprise.
        let mut s = past(6, &[("node.exe", [1.0, 1229.0, 0.0, 0.0, 0.0])]);
        recent(&mut s, 60, 20.0, &[("node.exe", [1.0, 1229.0, 0.0, 0.0, 0.0])]);
        assert!(advice(&s, &state(vec![node]), &[], NOW).is_empty());
    }

    #[test]
    fn heavy_in_the_background() {
        let mut s = past(4, &[("premiere.exe", [1.0, 4096.0, 0.0, 0.0, 0.0])]);
        recent(&mut s, 60, 20.0, &[("premiere.exe", [1.0, 4096.0, 0.0, 0.0, 0.0])]);
        let p = proc("premiere.exe", "C:\\Adobe\\premiere.exe");
        assert!(advice(&s, &state(vec![p.clone()]), &[], NOW).is_empty()); // never seen in front
        s.seen.get_mut("premiere.exe").unwrap().front = NOW - 5 * HOUR;
        assert_eq!(one(&s, p.clone()).0, Reason::Background);
        s.seen.get_mut("premiere.exe").unwrap().front = NOW - HOUR;
        assert!(advice(&s, &state(vec![p]), &[], NOW).is_empty());
    }

    #[test]
    fn memory_that_only_grows() {
        let p = proc("leak.exe", "C:\\a\\leak.exe");
        let run = |f: &dyn Fn(i64) -> f32| {
            let mut s = past(3, &[("leak.exe", QUIET)]);
            for i in (0..360).rev() {
                s.add_minute(NOW - i * 60, [20.0; 5], &HashMap::from([("leak.exe".to_string(), [1.0, f(i), 0.0, 0.0, 0.0])]));
            }
            s
        };
        assert_eq!(one(&run(&|i| 400.0 + (360 - i) as f32 * 7.0), p.clone()).0, Reason::Growing);
        assert!(advice(&run(&|i| if i > 100 { 2500.0 } else { 2600.0 }), &state(vec![p]), &[], NOW).is_empty());
    }

    #[test]
    fn new_today_and_heavy() {
        let mut s = past(3, &[("old.exe", QUIET)]);
        recent(&mut s, 12, 30.0, &[("fresh.exe", [12.0, 200.0, 0.0, 0.0, 0.0]), ("old.exe", QUIET)]);
        assert_eq!(one(&s, proc("fresh.exe", "C:\\a\\fresh.exe")).0, Reason::New);
        // On the first days everything is new: stay quiet.
        let mut s = past(1, &[("old.exe", QUIET)]);
        recent(&mut s, 12, 30.0, &[("fresh.exe", [12.0, 200.0, 0.0, 0.0, 0.0])]);
        assert!(advice(&s, &state(vec![proc("fresh.exe", "C:\\a\\fresh.exe")]), &[], NOW).is_empty());
    }

    #[test]
    fn at_most_three_and_the_oddest_first() {
        let s = past(0, &[]);
        let mut v: Vec<Proc> = (0..5).map(|i| Proc { sign: Sign::Unsigned, online: true,
            ..proc(&format!("a{i}.exe"), &format!("C:\\a\\a{i}.exe")) }).collect();
        v.push(Proc { sign: Sign::Broken, ..proc("z.exe", "C:\\a\\z.exe") });
        let a = advice(&s, &state(v), &[], NOW);
        assert_eq!((a.len(), a[0].reason), (3, Reason::Changed));
    }
}
