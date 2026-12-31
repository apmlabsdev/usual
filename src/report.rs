//! What the window and usual-ctl show, as plain words and numbers.
use std::collections::{HashMap, HashSet};

use crate::advice::{advice, size, Advice};
use crate::history::{Now, Proc, Store, Use, ALL, CPU, GPU, IO, MEM, VMEM};
use crate::os::{self, Sign};
use crate::usual::{self, limits, Range, Unusual};
use crate::catalog;

#[derive(Clone, Debug)]
pub struct Row {
    pub key: String,
    pub name: String,
    /// "22% CPU"
    pub value: String,
    /// "usually 1%", empty when not known.
    pub usually: String,
    /// One line under the name.
    pub note: String,
    pub procs: usize,
    /// Metric that stood out for this row, when known.
    pub what: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct Look {
    pub name: String,
    pub advice: Advice,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub headline: String,
    pub detail: String,
    pub unusual: Vec<Row>,
    pub look: Vec<Look>,
    pub rest: Vec<Row>,
}

pub fn amount(what: usize, v: f32) -> String {
    match what {
        CPU if v > 0.0 && v < 0.95 => "under 1% CPU".into(),
        CPU => format!("{v:.0}% CPU"),
        MEM => format!("{} memory", size(v)),
        IO => format!("{v:.0} MB/s files"),
        GPU => format!("{v:.0}% graphics"),
        _ => format!("{} video memory", size(v)),
    }
}

fn usually(u: &Unusual) -> String {
    format!("usually {}{}", bare(u.what, u.usually), if u.slowed { " when busy" } else { "" })
}

/// The amount without the word after it: "2.9 GB", "1%".
fn bare(what: usize, v: f32) -> String {
    match what {
        MEM | VMEM if v < 1.0 => "nothing".into(),
        MEM | VMEM => size(v),
        _ if v < 0.05 => "0%".into(),
        _ => amount(what, v).rsplit_once(' ').map_or(String::new(), |x| x.0.into()),
    }
}

/// "0.6 GB of 8.0 GB", or only the first part when graphics borrow the memory of the PC.
pub fn video_memory(used: f32, card: f32) -> String {
    if card > 0.0 { format!("{} of {}", size(used), size(card)) } else { size(used) }
}

/// "14:05", in the person's time.
pub fn clock(t: i64, offset: i64) -> String {
    let s = (t + offset).rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, s % 3600 / 60)
}

pub fn ago(secs: i64) -> String {
    let one = |n: i64, w: &str| if n == 1 { format!("1 {w}") } else { format!("{n} {w}s") };
    match secs {
        s if s < 60 => "under a minute".into(),
        s if s < 3600 => one(s / 60, "minute"),
        s if s < 2 * 86_400 => one(s / 3600, "hour"),
        s => one(s / 86_400, "day"),
    }
}

pub fn app_name(store: &Store, key: &str) -> String {
    catalog::name(key, store.seen.get(key).map_or("", |s| s.label.as_str()))
}

/// A reading from before the last few minutes: the recorder is off or the PC slept.
pub fn is_old(now: &Now, t: i64) -> bool {
    t - now.t > 180
}

/// When the file itself is the question, its file name is shown: anyone can call a file chrome.exe.
fn look_name(store: &Store, a: &Advice) -> String {
    match os::path_file_name(&a.path) {
        Some(file) if a.about != a.key => file.into(),
        _ => app_name(store, &a.key),
    }
}

/// Is the name of this app only taken from a file without a verified publisher?
pub fn name_is_a_claim(now: &Now, key: &str) -> bool {
    now.procs.iter().any(|p| p.key == key && matches!(p.sign, Sign::Unsigned | Sign::Broken))
}

/// Plain label for a "Worth a look" reason id (shown in Settings).
pub fn reason_label(id: &str) -> &'static str {
    match id {
        "changed" => "file changed after signing",
        "windows-name" => "Windows name in another folder",
        "temp-unsigned" => "runs from Downloads or temp without verified publisher",
        "unsigned-online" => "no verified publisher and connected",
        "growing" => "memory keeps growing",
        "long-running" => "running for days",
        "background" => "heavy in the background",
        "new" => "new here today",
        _ => "silenced question",
    }
}

/// Plain metric name.
pub fn metric_name(what: usize) -> &'static str {
    match what {
        CPU => "Processor",
        MEM => "Memory",
        IO => "Files",
        GPU => "Graphics",
        _ => "Video memory",
    }
}

/// Below this a number is not worth showing.
const SHOWN: Use = [0.1, 1.0, 0.5, 1.0, 1.0];

/// The two largest numbers worth showing for an app.
fn summary(u: &Use) -> String {
    let mut v: Vec<(f32, usize)> = ALL.iter().map(|&i| (u[i] / limits::FLOOR[i], i)).collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    let shown: Vec<String> = v.iter().take(2)
        .filter(|(_, i)| u[*i] >= SHOWN[*i])
        .map(|(_, i)| amount(*i, u[*i])).collect();
    if shown.is_empty() { "almost nothing".into() } else { shown.join(", ") }
}

/// Use of each app at this moment, all its processes together.
pub fn live(now: &Now) -> Vec<(String, Use)> {
    let mut m: HashMap<&str, Use> = HashMap::new();
    for p in &now.procs {
        m.entry(&p.key).or_default().iter_mut().zip(&p.usage).for_each(|(s, v)| *s += v);
    }
    let mut v: Vec<_> = m.into_iter().map(|(k, u)| (k.to_string(), u)).collect();
    usual::sort(&mut v, None);
    v
}

/// `only`: show and sort by one kind of use (`CPU`, `MEM`, `IO`, `GPU`, `VMEM`) instead of all.
pub fn report(store: &Store, now: &Now, range: Range, only: Option<usize>, t: i64) -> Report {
    let base = usual::usual(store, t);
    let muted: HashSet<String> = store.mutes(t).into_iter().map(|m| m.key).collect();
    let mut found: Vec<Unusual> = usual::unusual(store, &base, range, only, t)
        .into_iter()
        .filter(|u| !muted.contains(&u.key))
        .collect();
    let slowed = usual::slowed(store, &base, range, t)
        .filter(|s| only.is_none_or(|o| o == CPU) && !muted.contains(&s.key));
    // An app can be above usual in memory and still be the one that is slowed down: say both.
    let both = slowed.as_ref().filter(|s| found.iter().any(|u| u.key == s.key)).cloned();
    if both.is_none() {
        found.extend(slowed);
    }
    let count = |k: &str| now.procs.iter().filter(|p| p.key == k).count();
    let unusual: Vec<Row> = found.iter().map(|u| {
        let when = match range {
            Range::Now => String::new(),
            _ => format!("From {} to {}. ", clock(u.from, store.offset), clock(u.to, store.offset)),
        };
        let what = if u.slowed {
            "Gets less than usual while the processor is full.".to_string()
        } else if let Some(s) = both.as_ref().filter(|s| s.key == u.key) {
            let when = match range {
                Range::Now => String::new(),
                _ => format!(" from {} to {}", clock(s.from, store.offset), clock(s.to, store.offset)),
            };
            format!("It also gets less processor than usual{when}: {}, {}.", amount(CPU, s.value), usually(s))
        } else {
            catalog::find(&u.key).map_or(String::new(), |e| e.what.clone())
        };
        Row { key: u.key.clone(), name: app_name(store, &u.key), value: amount(u.what, u.value),
            usually: usually(u), note: format!("{when}{what}").trim().to_string(), procs: count(&u.key), what: Some(u.what) }
    }).collect();

    let shown: HashSet<&str> = found.iter().map(|u| u.key.as_str()).collect();
    let mut all = if range == Range::Now { live(now) } else { usual::busiest(store, range, only, t) };
    if let Some(o) = only {
        all.retain(|(_, u)| u[o] >= SHOWN[o]);
        usual::sort(&mut all, only);
    }
    let rest = all.iter().filter(|(k, _)| !shown.contains(k.as_str())).map(|(k, u)| Row {
        key: k.clone(), name: app_name(store, k), value: only.map_or_else(|| summary(u), |o| amount(o, u[o])),
        usually: only.and_then(|o| base.get(k).filter(|b| b.p90[o].is_finite()).map(|b| format!("usually {}", bare(o, b.p50[o])))).unwrap_or_default(),
        note: catalog::find(k).map_or(String::new(), |e| e.what.clone()), procs: count(k), what: only,
    }).collect();

    let days = usual::days_learned(store, t);
    let measured = store.minutes.iter().filter(|m| m.t >= t - range.seconds()).count();
    let (headline, detail) = if measured < limits::MINUTES_IN_A_ROW && days >= limits::DAYS {
        ("Just started measuring".into(), "The comparison with your usual appears after 5 minutes.".into())
    } else if !unusual.is_empty() {
        let verb = if range == Range::Now { "is" } else { "was" };
        (match only {
            Some(MEM) => format!("More memory {verb} used than usual"),
            Some(IO) => format!("More file activity {verb} seen than usual"),
            Some(GPU) => format!("Graphics {verb} busier than usual"),
            Some(VMEM) => format!("More video memory {verb} used than usual"),
            Some(CPU) => format!("The processor {verb} busier than usual"),
            _ => format!("Your PC {verb} busier than usual"),
        }, String::new())
    } else if days < limits::DAYS {
        ("Still learning what is usual".into(), format!(
            "Day {} of {}. Until then you see what each app uses, without a comparison.", days + 1, limits::DAYS + 1))
    } else if only.is_some_and(|o| base.values().all(|b| b.p90[o].is_infinite())) {
        ("Still learning what is usual".into(), "This was not measured for long enough yet. Until then you see what each app uses, without a comparison.".into())
    } else if let Some(o) = only {
        let what = match o { CPU => "processor use", MEM => "memory", IO => "file activity", GPU => "graphics", _ => "video memory" };
        (format!("Nothing unusual in {what}"), String::new())
    } else {
        ("Nothing unusual found".into(),
            "If something still feels slow, it can be heat, a heavier project or its settings. This app cannot see those.".into())
    };
    // Old readings say nothing about what runs now.
    let look = if is_old(now, t) { Vec::new() } else { advice(store, now, &store.answers(), t) }.into_iter()
        .map(|a| Look { name: look_name(store, &a), advice: a }).collect();
    Report { headline, detail, unusual, look, rest }
}

/// Privacy-safe plain-text report (never includes file paths, usernames, or IP addresses).
pub fn plain_export(store: &Store, now: &Now, range: Range, t: i64) -> String {
    let r = report(store, now, range, None, t);
    let [cpu, mem, io, gpu, vmem] = now.total;
    let mut lines = vec![
        format!("Usual {} ({}) — {}", env!("CARGO_PKG_VERSION"), os::OS_NAME, r.headline),
    ];
    if !r.detail.is_empty() {
        lines.push(r.detail.clone());
    }
    let mut sys = format!("Whole computer: {cpu:.0}% CPU, {} of {} memory", size(mem), size(now.mem_total));
    if io >= 1.0 {
        sys.push_str(&format!(", {io:.0} MB/s files"));
    }
    if now.gpu_available || gpu > 0.0 || vmem > 0.0 {
        sys.push_str(&format!(", {gpu:.0}% graphics, {} video memory", video_memory(vmem, now.vmem_total)));
    }
    lines.push(sys);
    if !r.unusual.is_empty() {
        lines.push(String::new());
        lines.push("Not as usual:".into());
        for x in &r.unusual {
            let parts = if x.procs > 1 { format!(" ({} parts)", x.procs) } else { String::new() };
            lines.push(format!("- {}{parts}: {}, {}", x.name, x.value, x.usually));
        }
    }
    if !r.look.is_empty() {
        lines.push(String::new());
        lines.push("Worth a look:".into());
        for l in &r.look {
            lines.push(format!("- {} {}", l.name, l.advice.text));
        }
    }
    if !r.rest.is_empty() {
        lines.push(String::new());
        lines.push("Top apps:".into());
        for x in r.rest.iter().take(10) {
            let parts = if x.procs > 1 { format!(" ({} parts)", x.procs) } else { String::new() };
            lines.push(format!("- {}{parts}: {}", x.name, x.value));
        }
    }
    lines.join("\n")
}

/// What a startup entry usually uses, or that it is running now. Empty when Usual has not seen it.
pub fn startup_note(base: &HashMap<String, usual::Base>, now: &Now, e: &os::StartupEntry) -> String {
    let Some(file) = os::path_file_name(&e.path) else { return String::new() };
    let key = crate::apps::key(file, &e.path, &[]);
    if let Some(b) = base.get(&key) {
        return format!("usually {}, {}", amount(CPU, b.p50[CPU]), amount(MEM, b.p50[MEM]));
    }
    if now.procs.iter().any(|p| p.key == key) {
        return "running now".into();
    }
    String::new()
}

/// One line about a process: "chrome.exe, 310 MB, 2 hours, verified publisher".
pub fn proc_line(p: &Proc, t: i64) -> String {
    let mut s = vec![summary(&p.usage)];
    if p.start > 0 {
        s.push(format!("running for {}", ago(t - p.start)));
    }
    if !p.path.is_empty() {
        s.push(match p.sign {
            Sign::Signed => "verified publisher",
            Sign::Unsigned => "no verified publisher",
            Sign::Broken => "changed after signing",
            Sign::Unknown => "publisher: can't check",
        }.into());
    }
    s.push(if p.online { "has been connected to the internet" } else { "no connection seen" }.into());
    s.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usual::tests::{past, recent, NOW};

    #[test]
    fn reads_like_the_design() {
        let mut s = past(3, &[("onedrive.exe", [1.0, 300.0, 0.0, 0.0, 0.0]), ("chrome.exe", [2.0, 3072.0, 0.0, 0.0, 0.0]),
            ("adobe premiere pro.exe", [85.0, 4000.0, 0.0, 0.0, 0.0])]);
        recent(&mut s, 10, 98.0, &[("onedrive.exe", [22.0, 300.0, 0.0, 0.0, 0.0]), ("chrome.exe", [2.0, 9216.0, 0.0, 0.0, 0.0]),
            ("adobe premiere pro.exe", [55.0, 4000.0, 0.0, 0.0, 0.0])]);
        let r = report(&s, &Now::default(), Range::Now, None, NOW);
        assert_eq!(r.headline, "Your PC is busier than usual");
        let lines: Vec<String> = r.unusual.iter().map(|x| format!("{} | {} | {}", x.name, x.value, x.usually)).collect();
        assert!(lines.contains(&"OneDrive | 22% CPU | usually 1%".to_string()), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("Google Chrome | 9.0 GB memory | usually 3.") || l.starts_with("Google Chrome | 9.0 GB memory | usually 2.")), "{lines:?}");
        assert!(lines[2].starts_with("Premiere Pro | 55% CPU | usually 8") && lines[2].ends_with("% when busy"), "{lines:?}");
        let r = report(&s, &Now::default(), Range::Hour, None, NOW);
        assert!(r.headline.contains("was") && r.unusual[0].note.starts_with("From "));
    }

    #[test]
    fn a_slowed_app_is_named_even_when_its_memory_is_unusual() {
        let mut s = past(3, &[("p.exe", [85.0, 2000.0, 0.0, 0.0, 0.0])]);
        recent(&mut s, 10, 98.0, &[("p.exe", [55.0, 9000.0, 0.0, 0.0, 0.0])]);
        let r = report(&s, &Now::default(), Range::Now, None, NOW);
        assert!(r.unusual.len() == 1 && r.unusual[0].note.contains("less processor than usual: 55% CPU"), "{r:?}");
    }

    #[test]
    fn one_kind_of_use_at_a_time() {
        let mut s = past(3, &[("a.exe", [1.0, 300.0, 0.0, 0.0, 0.0]), ("b.exe", [2.0, 900.0, 0.0, 0.0, 700.0])]);
        recent(&mut s, 10, 50.0, &[("a.exe", [30.0, 2000.0, 0.0, 0.0, 0.0]), ("b.exe", [2.0, 900.0, 0.0, 0.0, 700.0])]);
        let see = |o| {
            let r = report(&s, &Now::default(), Range::Hour, Some(o), NOW);
            let l = |v: &[Row]| v.iter().map(|x| format!("{} {} {}", x.name, x.value, x.usually)).collect::<Vec<_>>().join("; ");
            (l(&r.unusual), l(&r.rest))
        };
        assert!(see(CPU).0.starts_with("a.exe 30% CPU") && see(CPU).1.starts_with("b.exe 2% CPU usually 2%"), "{:?}", see(CPU));
        assert!(see(MEM).0.starts_with("a.exe 2.0 GB memory") && see(MEM).1.starts_with("b.exe 900 MB memory usually"), "{:?}", see(MEM));
        assert_eq!(report(&s, &Now::default(), Range::Hour, Some(VMEM), NOW).headline, "Nothing unusual in video memory");
        assert!(see(VMEM).0.is_empty() && see(VMEM).1.starts_with("b.exe 700 MB video memory usually"), "{:?}", see(VMEM)); // a.exe uses none
    }

    #[test]
    fn a_closed_app_is_compared_by_the_minutes_it_ran() {
        let mut s = past(3, &[("p.exe", [50.0, 4000.0, 0.0, 0.0, 1900.0]), ("a.exe", [1.0, 900.0, 0.0, 0.0, 0.0])]);
        recent(&mut s, 60, 50.0, &[("a.exe", [1.0, 900.0, 0.0, 0.0, 0.0])]);
        for i in 0..6 {
            let m = s.minutes.iter_mut().find(|m| m.t == NOW - i * 60).unwrap();
            m.apps.push(("p.exe".into(), [50.0, 4000.0, 0.0, 0.0, 1900.0]));
        }
        let r = report(&s, &Now::default(), Range::Hour, Some(MEM), NOW);
        assert_eq!((r.rest[0].name.as_str(), r.rest[0].value.as_str()), ("p.exe", amount(MEM, 4000.0).as_str()));
    }

    #[test]
    fn startup_entries_show_usual_or_running() {
        let s = past(3, &[("chrome.exe", [2.0, 3000.0, 0.0, 0.0, 0.0])]);
        let base = usual::usual(&s, NOW);
        let e = |path: &str| os::StartupEntry { name: "x".into(), path: path.into(), scope: "you".into() };
        let note = startup_note(&base, &Now::default(), &e("C:\\Apps\\chrome.exe"));
        assert!(note.starts_with("usually ") && note.contains("memory"), "{note}");
        let hot = Now {
            procs: vec![Proc { pid: 1, name: "spotify.exe".into(), path: "C:\\Apps\\spotify.exe".into(), key: "spotify.exe".into(), ..Default::default() }],
            ..Default::default()
        };
        assert_eq!(startup_note(&base, &hot, &e("C:\\Apps\\spotify.exe")), "running now");
        assert_eq!(startup_note(&base, &hot, &os::StartupEntry { name: "x".into(), path: "".into(), scope: "you".into() }), "");
    }

    #[test]
    fn does_not_call_an_unmeasured_number_usual() {
        let mut s = past(3, &[("a.exe", [1.0, 900.0, 0.0, 0.0, 0.0])]);
        for d in s.days.values_mut() {
            d.values_mut().for_each(|a| a.levels[VMEM] = Default::default()); // an older version
        }
        recent(&mut s, 10, 50.0, &[("a.exe", [1.0, 900.0, 0.0, 0.0, 700.0])]);
        assert_eq!(report(&s, &Now::default(), Range::Now, Some(VMEM), NOW).headline, "Still learning what is usual");
        assert_eq!(report(&s, &Now::default(), Range::Now, Some(MEM), NOW).headline, "Nothing unusual in memory");
    }

    #[test]
    fn says_nothing_about_usual_before_it_measured() {
        let s = past(4, &[("a.exe", [1.0, 300.0, 0.0, 0.0, 0.0])]);
        assert_eq!(report(&s, &Now::default(), Range::Now, None, NOW).headline, "Just started measuring");
    }

    #[test]
    fn first_days_make_no_comparison() {
        let mut s = past(1, &[("a.exe", [1.0, 300.0, 0.0, 0.0, 0.0])]);
        recent(&mut s, 10, 98.0, &[("a.exe", [90.0, 9000.0, 0.0, 0.0, 0.0])]);
        let r = report(&s, &Now::default(), Range::Hour, None, NOW);
        assert_eq!(r.headline, "Still learning what is usual");
        assert!(r.detail.starts_with("Day 2 of 4") && r.unusual.is_empty() && r.rest[0].usually.is_empty());
    }

    #[test]
    fn muted_app_is_hidden_from_unusual_and_export_has_no_paths() {
        let dir = crate::history::tests::tmp("muted-export");
        let mut s = past(3, &[("onedrive.exe", [1.0, 300.0, 0.0, 0.0, 0.0])]);
        s.dir = dir.clone();
        recent(&mut s, 10, 60.0, &[("onedrive.exe", [22.0, 300.0, 0.0, 0.0, 0.0])]);
        let state = Now {
            t: NOW,
            total: [60.0, 8000.0, 5.0, 0.0, 0.0],
            mem_total: 16_000.0,
            procs: vec![Proc {
                pid: 10,
                name: "OneDrive.exe".into(),
                path: "C:\\Users\\secretuser\\OneDrive.exe".into(),
                key: "onedrive.exe".into(),
                usage: [22.0, 300.0, 0.0, 0.0, 0.0],
                ..Default::default()
            }],
            ..Default::default()
        };
        let exported = plain_export(&s, &state, Range::Now, NOW);
        assert!(exported.contains("OneDrive") && !exported.contains("secretuser"));
        assert_eq!(report(&s, &state, Range::Now, None, NOW).unusual.len(), 1);
        s.mute("onedrive.exe", NOW + 3600, NOW).unwrap();
        assert!(report(&s, &state, Range::Now, None, NOW).unusual.is_empty());
        assert_eq!(report(&s, &state, Range::Day, None, NOW + 7200).unusual.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
