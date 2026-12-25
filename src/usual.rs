//! What is usual for each app on this PC, and what is not.
use std::collections::HashMap;

use crate::history::{Hist, Store, Use, ALL, CPU};

/// All limits in one place, to tune on real PCs.
pub mod limits {
    use crate::history::Use;
    /// Earlier days with data before the app may say "usually".
    pub const DAYS: usize = 3;
    /// A day counts for an app that ran at least this many minutes in it.
    pub const DAY_MINUTES: u32 = 5;
    pub const TIMES_USUAL: f32 = 2.0;
    pub const MINUTES_IN_A_ROW: usize = 5;
    /// Smaller than this is never worth a word: CPU %, memory MB, files MB/s, graphics %, video memory MB.
    pub const FLOOR: Use = [5.0, 500.0, 20.0, 15.0, 500.0];
    pub const PC_FULL: f32 = 85.0;
    /// CPU % from which a minute counts as "working" for the slowed-down check.
    pub const WORKING: f32 = 10.0;
    pub const WORKING_MINUTES: u32 = 30;
    /// Slowed down = below this share of what it usually gets while working.
    pub const SLOWED: f32 = 0.75;
}
use limits::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Now,
    Hour,
    Day,
}

impl Range {
    pub fn seconds(self) -> i64 {
        match self {
            Range::Now => 6 * 60,
            Range::Hour => 3600,
            Range::Day => 86_400,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Base {
    pub p50: Use,
    /// Infinite for a number that was not measured on enough days, so nothing is ever above it.
    pub p90: Use,
    /// Usual CPU while working, when it works often enough to know.
    pub working: Option<f32>,
}

/// What is usual, from the last 14 days without today. Apps with too few days are left out.
pub fn usual(store: &Store, now: i64) -> HashMap<String, Base> {
    let today = store.day_of(now);
    let mut sum: HashMap<&str, ([usize; 5], [Hist; 5])> = HashMap::new();
    for (_, day) in store.days.range(today - crate::history::KEEP_DAYS..today) {
        for (k, a) in day {
            if a.minutes() >= DAY_MINUTES {
                let e = sum.entry(k).or_default();
                for i in ALL {
                    e.0[i] += (a.levels[i].count() >= DAY_MINUTES) as usize;
                    e.1[i].merge(&a.levels[i]);
                }
            }
        }
    }
    sum.into_iter()
        .filter(|(_, (days, _))| days[CPU] >= DAYS)
        .map(|(k, (days, h))| {
            let work = h[CPU].above(WORKING);
            let base = Base {
                p50: ALL.map(|i| h[i].quantile(0.5)),
                p90: ALL.map(|i| if days[i] >= DAYS { h[i].quantile(0.9) } else { f32::INFINITY }),
                working: (work.count() >= WORKING_MINUTES).then(|| work.quantile(0.5)),
            };
            (k.to_string(), base)
        })
        .collect()
}

/// Earlier days with any data: "day 2 of 3".
pub fn days_learned(store: &Store, now: i64) -> usize {
    store.days.range(..store.day_of(now)).filter(|(_, d)| !d.is_empty()).count()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unusual {
    pub key: String,
    /// CPU, MEM, IO or GPU.
    pub what: usize,
    pub value: f32,
    pub usually: f32,
    pub from: i64,
    pub to: i64,
    /// Gets less than usual while the processor is full (`what` is CPU).
    pub slowed: bool,
}

/// The longest stretch of minutes in a row where `f` gives a value: (average, from, to).
/// A minute with no reading (PC asleep, app closed) ends a stretch.
fn longest(store: &Store, since: i64, f: impl Fn(&crate::history::Minute) -> Option<f32>) -> Option<(f32, i64, i64)> {
    let mut best: Option<(usize, f32, i64, i64)> = None;
    let mut run: Option<(usize, f32, i64, i64)> = None;
    for m in store.minutes.iter().filter(|m| m.t >= since) {
        run = f(m).map(|v| match run {
            Some((n, sum, from, to)) if m.t - to <= 90 => (n + 1, sum + v, from, m.t),
            _ => (1, v, m.t, m.t),
        });
        if let Some(r) = run {
            if best.is_none_or(|b| r.0 >= b.0) {
                best = Some(r);
            }
        }
    }
    best.filter(|b| b.0 >= MINUTES_IN_A_ROW).map(|(n, sum, from, to)| (sum / n as f32, from, to))
}

/// `only`: look at one kind of use instead of all.
pub fn unusual(store: &Store, base: &HashMap<String, Base>, range: Range, only: Option<usize>, now: i64) -> Vec<Unusual> {
    let since = now - range.seconds();
    let mut out: Vec<(f32, Unusual)> = Vec::new();
    for (key, b) in base {
        let mut best: Option<(f32, Unusual)> = None;
        for what in ALL.into_iter().filter(|w| only.is_none_or(|o| o == *w)) {
            let limit = (b.p90[what] * TIMES_USUAL).max(FLOOR[what]);
            let over = |m: &crate::history::Minute| m.get(key).map(|u| u[what]).filter(|v| *v > limit);
            if let Some((value, from, to)) = longest(store, since, over) {
                let score = (value - b.p50[what]) / FLOOR[what];
                if best.as_ref().is_none_or(|x| score > x.0) {
                    let u = Unusual { key: key.clone(), what, value, usually: b.p50[what], from, to, slowed: false };
                    best = Some((score, u));
                }
            }
        }
        out.extend(best);
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.key.cmp(&b.1.key)));
    out.into_iter().map(|x| x.1).collect()
}

/// The app that lost the most: it works, the processor is full, and it gets less than usual.
/// Only says what is seen, not why.
pub fn slowed(store: &Store, base: &HashMap<String, Base>, range: Range, now: i64) -> Option<Unusual> {
    let since = now - range.seconds();
    base.iter()
        .filter_map(|(key, b)| {
            let usually = b.working?;
            let less = |m: &crate::history::Minute| {
                let v = m.get(key)?[CPU];
                (m.total[CPU] >= PC_FULL && v >= WORKING && v < usually * SLOWED).then_some(v)
            };
            let (value, from, to) = longest(store, since, less)?;
            Some(Unusual { key: key.clone(), what: CPU, value, usually, from, to, slowed: true })
        })
        .max_by(|a, b| (a.usually - a.value).total_cmp(&(b.usually - b.value)))
}

/// Most first: by one kind of use, or by whichever stands out the most.
pub fn sort(v: &mut [(String, Use)], only: Option<usize>) {
    let weight = |u: &Use| only.map_or_else(|| ALL.iter().map(|&i| u[i] / FLOOR[i]).fold(0.0, f32::max), |i| u[i]);
    v.sort_by(|a, b| weight(&b.1).total_cmp(&weight(&a.1)).then_with(|| a.0.cmp(&b.0)));
}

/// Average use of every app over the range, the largest first. Without `only`, minutes without the
/// app count as 0. With it, only the minutes the app ran count, like in what is usual for it.
pub fn busiest(store: &Store, range: Range, only: Option<usize>, now: i64) -> Vec<(String, Use)> {
    let since = now - range.seconds();
    let mut n = 0f32;
    let mut sum: HashMap<&str, (f32, Use)> = HashMap::new();
    for m in store.minutes.iter().filter(|m| m.t >= since) {
        n += 1.0;
        for (k, u) in &m.apps {
            let e = sum.entry(k).or_default();
            e.0 += 1.0;
            e.1.iter_mut().zip(u).for_each(|(s, v)| *s += v);
        }
    }
    let mut v: Vec<_> = sum.into_iter().map(|(k, (ran, u))| (k.to_string(), u.map(|x| x / if only.is_some() { ran } else { n }))).collect();
    sort(&mut v, only);
    v
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::history::DAY;
    use std::path::PathBuf;

    pub const NOW: i64 = 1_800_000_000;

    /// `days` earlier days, two hours each, with these apps.
    pub fn past(days: i64, apps: &[(&str, Use)]) -> Store {
        let mut s = Store::new(PathBuf::new(), 0);
        let map: HashMap<String, Use> = apps.iter().map(|(k, u)| (k.to_string(), *u)).collect();
        for d in (1..=days).rev() {
            for m in 0..120 {
                s.add_minute(NOW - d * DAY + m * 60, [20.0, 8000.0, 0.0, 0.0, 0.0], &map);
            }
        }
        s
    }

    /// The last `n` minutes, one entry per minute, ending now.
    pub fn recent(s: &mut Store, n: i64, total: f32, apps: &[(&str, Use)]) {
        let map: HashMap<String, Use> = apps.iter().map(|(k, u)| (k.to_string(), *u)).collect();
        for i in (0..n).rev() {
            s.add_minute(NOW - i * 60, [total, 9000.0, 0.0, 0.0, 0.0], &map);
        }
    }

    const QUIET: Use = [1.0, 300.0, 0.0, 0.0, 0.0];

    #[test]
    fn finds_what_is_unusual_with_the_right_numbers() {
        let mut s = past(3, &[("onedrive.exe", QUIET), ("steady.exe", [30.0, 300.0, 0.0, 0.0, 0.0])]);
        recent(&mut s, 10, 60.0, &[("onedrive.exe", [22.0, 300.0, 0.0, 0.0, 0.0]), ("steady.exe", [32.0, 300.0, 0.0, 0.0, 0.0])]);
        let v = unusual(&s, &usual(&s, NOW), Range::Now, None, NOW);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].key.as_str(), v[0].what), ("onedrive.exe", CPU));
        assert!((v[0].value - 22.0).abs() < 0.1 && (v[0].usually - 1.0).abs() < 0.13);
        let hour = unusual(&s, &usual(&s, NOW), Range::Hour, None, NOW);
        assert_eq!((hour[0].from, hour[0].to), (NOW - 540, NOW));
    }

    #[test]
    fn never_says_usually_before_three_days() {
        for days in 0..3 {
            let mut s = past(days, &[("a.exe", QUIET)]);
            recent(&mut s, 10, 60.0, &[("a.exe", [90.0, 9000.0, 0.0, 0.0, 0.0])]);
            assert!(usual(&s, NOW).is_empty(), "{days} days");
            assert_eq!(days_learned(&s, NOW), days as usize);
        }
    }

    #[test]
    fn short_or_small_is_left_alone() {
        let mut s = past(4, &[("a.exe", QUIET), ("b.exe", [0.1, 10.0, 0.0, 0.0, 0.0])]);
        recent(&mut s, 4, 60.0, &[("a.exe", [50.0, 300.0, 0.0, 0.0, 0.0]), ("b.exe", [4.0, 400.0, 0.0, 0.0, 0.0])]);
        assert!(unusual(&s, &usual(&s, NOW), Range::Hour, None, NOW).is_empty());
    }

    #[test]
    fn a_number_that_was_not_measured_before_is_not_unusual() {
        let mut s = past(3, &[("game.exe", [1.0, 300.0, 0.0, 0.0, 0.0])]);
        for d in s.days.values_mut() {
            d.get_mut("game.exe").unwrap().levels[crate::history::VMEM] = Hist::default(); // an older version
        }
        recent(&mut s, 10, 60.0, &[("game.exe", [1.0, 300.0, 0.0, 0.0, 6000.0])]);
        assert!(unusual(&s, &usual(&s, NOW), Range::Now, None, NOW).is_empty());
        let mut s = past(3, &[("game.exe", [1.0, 300.0, 0.0, 0.0, 900.0])]);
        recent(&mut s, 10, 60.0, &[("game.exe", [1.0, 300.0, 0.0, 0.0, 6000.0])]);
        assert_eq!(unusual(&s, &usual(&s, NOW), Range::Now, None, NOW)[0].what, crate::history::VMEM);
        assert!(unusual(&s, &usual(&s, NOW), Range::Now, Some(CPU), NOW).is_empty());
    }

    #[test]
    fn gap_breaks_run() {
        let mut s = past(3, &[("a.exe", QUIET)]);
        let hot = HashMap::from([("a.exe".to_string(), [50.0, 300.0, 0.0, 0.0, 0.0])]);
        for t in [-900, -840, -780, 0 - 120, -60, 0] {
            s.add_minute(NOW + t, [60.0, 0.0, 0.0, 0.0, 0.0], &hot);
        }
        assert!(unusual(&s, &usual(&s, NOW), Range::Hour, None, NOW).is_empty());
    }

    #[test]
    fn notices_the_app_that_was_slowed_down() {
        let mut s = past(3, &[("premiere.exe", [85.0, 4000.0, 0.0, 0.0, 0.0]), ("onedrive.exe", QUIET)]);
        recent(&mut s, 10, 97.0, &[("premiere.exe", [55.0, 4000.0, 0.0, 0.0, 0.0]), ("onedrive.exe", [40.0, 300.0, 0.0, 0.0, 0.0])]);
        let b = usual(&s, NOW);
        let x = slowed(&s, &b, Range::Now, NOW).unwrap();
        assert_eq!(x.key, "premiere.exe");
        // Same use on a PC with room to spare: the app just has less to do.
        let mut s = past(3, &[("premiere.exe", [85.0, 4000.0, 0.0, 0.0, 0.0])]);
        recent(&mut s, 10, 60.0, &[("premiere.exe", [55.0, 4000.0, 0.0, 0.0, 0.0])]);
        assert!(slowed(&s, &b, Range::Now, NOW).is_none());
    }
}
