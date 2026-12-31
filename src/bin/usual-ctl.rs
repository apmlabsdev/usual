//! Usual from a terminal. Reads the same files as the window; opens no port.
use std::io::{IsTerminal, Read};

use serde_json::json;
use usual::history::{Now, Settings, Store, ThemeChoice, CPU, GPU, IO, MEM, VMEM};
use usual::os::{self, shell};
use usual::report::{self, app_name, Report, Row};
use usual::usual::{self as baseline, Range};
use usual::{catalog, now, recorder};

const HELP: &str = "\
usual-ctl: one command per line, from the arguments or from standard input.
  state [--json]        the computer in a few lines
  apps [now|hour|day] [cpu|memory|files|gpu|video] [count] [--json]
                        what is above usual, then the busiest (default: now, all kinds, 15)
  look [--json]         what is worth a look, numbered
  fine <number>         answer \"It's fine\"
  unfine                take back the last answer
  mute <name> [hours]   silence \"above usual\" for an app (forever, or for N hours)
  unmute <name>         watch a muted app again
  mutes                 list snoozed and muted apps
  app <name> [--json]   one app: what it is, baseline, processes, files and publishers
  history <name> [cpu|memory|files|gpu|video] [hour|day|days] [--json]
                        sparkline and stats for one app (or \"pc\" for whole computer);
                        \"days\" gives the last 14 daily usual levels
  summary [--json]      today compared with earlier days
  autostart [--json]    what starts with the computer (read-only)
  export [now|hour|day] [--json]
                        privacy-safe plain report (no file paths)
  describe <name>       a template for the public list of apps
  startup [on|off]      start with the computer
  notify [on|off]       desktop notifications when something stays unusual
  theme [system|light|dark]
                        window colour theme
  start | stop          start or stop measuring
  open [app]            open the window, on one app if named
  process <pid>         open the system process manager for a process id
  updates [open]        show current version and releases link (or open it in browser)
  clear yes             delete everything it learned
  wait <seconds>
  help
# starts a comment, \"quotes\" keep spaces together.
Exit code: 0 done, 1 stopped at an error, 2 nothing measured yet.";

struct Ctx {
    store: Store,
    now: Now,
}

fn load() -> Ctx {
    let dir = usual::data_dir();
    let now_file = Store::read_now(&dir).unwrap_or_default();
    Ctx { store: Store::load(dir, os::system::local_offset(), now()), now: now_file }
}

fn words(line: &str) -> Result<Vec<String>, String> {
    let (mut out, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            '#' if !quoted && !any => break,
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if quoted {
        return Err("a quote is not closed".into());
    }
    if any {
        out.push(cur);
    }
    Ok(out)
}

fn parse_metric(s: &str) -> Option<usize> {
    match s {
        "cpu" | "processor" => Some(CPU),
        "memory" | "mem" => Some(MEM),
        "files" | "io" | "disk" => Some(IO),
        "gpu" | "graphics" => Some(GPU),
        "video" | "vmem" => Some(VMEM),
        _ => None,
    }
}

fn row(r: &Row) -> String {
    let parts = if r.procs > 1 { format!(" ({} parts)", r.procs) } else { String::new() };
    let usually = if r.usually.is_empty() { String::new() } else { format!(", {}", r.usually) };
    format!("{}{parts}: {}{usually}", r.name, r.value)
}

fn row_json(r: &Row) -> serde_json::Value {
    json!({
        "key": r.key,
        "name": r.name,
        "value": r.value,
        "usually": r.usually,
        "note": r.note,
        "procs": r.procs,
    })
}

fn looks(r: &Report) -> String {
    if r.look.is_empty() {
        return "nothing worth a look".into();
    }
    r.look
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{}. {} {} [{}] {}", i + 1, l.name, l.advice.text, l.advice.reason.id(), l.advice.path))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The app whose name, file or key matches: exactly first, then partly.
fn pick(c: &Ctx, name: &str) -> Result<String, String> {
    let n = name.to_lowercase();
    let mut keys: Vec<String> = c.now.procs.iter().map(|p| p.key.clone()).chain(c.store.seen.keys().cloned()).collect();
    keys.sort();
    keys.dedup();
    // Many Windows services share one file: show them all rather than "no app called svchost".
    let file = |k: &str| c.now.procs.iter().any(|p| p.key == k && p.name.to_lowercase().trim_end_matches(".exe") == n.trim_end_matches(".exe"));
    let exact: Vec<_> = keys.iter().filter(|k| **k == n || k.trim_end_matches(".exe") == n || file(k) || app_name(&c.store, k).to_lowercase() == n).collect();
    let found = if exact.is_empty() {
        keys.iter().filter(|k| k.to_lowercase().contains(&n) || app_name(&c.store, k).to_lowercase().contains(&n)).collect()
    } else {
        exact
    };
    match found.as_slice() {
        [] => Err(format!("no app called {name}")),
        [k] => Ok(k.to_string()),
        many => Err(format!("{} match, name one: {}", many.len(), many.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

fn run(line: &str) -> Result<String, String> {
    let mut w = words(line)?;
    let Some(cmd) = w.first().cloned() else { return Ok(String::new()) };
    let as_json = w.iter().any(|x| x == "--json");
    w.retain(|x| x != "--json");
    let arg = |i: usize| w.get(i).map(|s| s.as_str());
    let need = |what: &str| arg(1).map(|_| w[1..].join(" ")).ok_or(format!("{cmd} needs {what}"));
    let dir = usual::data_dir();
    let t = now();
    match cmd.as_str() {
        "help" => Ok(HELP.into()),
        "state" => {
            let c = load();
            let r = report::report(&c.store, &c.now, Range::Now, None, t);
            let [cpu, mem, io, gpu, vmem] = c.now.total;
            let measuring = shell::is_running("recorder");
            if as_json {
                return Ok(serde_json::to_string_pretty(&json!({
                    "os": os::OS_NAME,
                    "measuring": measuring,
                    "last_reading": c.now.t,
                    "cpu_pct": cpu,
                    "memory_mb": mem,
                    "memory_total_mb": c.now.mem_total,
                    "files_mb_s": io,
                    "gpu_pct": gpu,
                    "vmem_mb": vmem,
                    "vmem_total_mb": c.now.vmem_total,
                    "gpu_available": c.now.gpu_available,
                    "processes": c.now.procs.len(),
                    "minutes_kept": c.store.minutes.len(),
                    "headline": r.headline,
                    "detail": r.detail,
                    "unusual": r.unusual.iter().map(row_json).collect::<Vec<_>>(),
                    "worth_a_look": r.look.len(),
                }))
                .map_err(|e| e.to_string())?);
            }
            let on = if measuring { "measuring" } else { "not measuring" };
            let mut s = format!(
                "{on}, last reading: {}\n{cpu:.0}% CPU, {:.1} of {:.1} GB memory, {io:.0} MB/s files, {gpu:.0}% graphics, {} video memory, {} processes, {} minutes kept\n{}",
                if c.now.t > 0 { report::ago(t - c.now.t) + " ago" } else { "none".into() },
                mem / 1024.0,
                c.now.mem_total / 1024.0,
                report::video_memory(vmem, c.now.vmem_total),
                c.now.procs.len(),
                c.store.minutes.len(),
                r.headline
            );
            if !r.detail.is_empty() {
                s += &format!("\n{}", r.detail);
            }
            r.unusual.iter().for_each(|x| s += &format!("\n{}", row(x)));
            Ok(format!("{s}\nworth a look: {}", r.look.len()))
        }
        "apps" => {
            let c = load();
            let (mut when, mut only, mut n) = (Range::Now, None, 15usize);
            for x in &w[1..] {
                if let Some(m) = parse_metric(x) {
                    only = Some(m);
                } else {
                    match x.as_str() {
                        "now" => when = Range::Now,
                        "hour" => when = Range::Hour,
                        "day" => when = Range::Day,
                        x => n = x.parse().map_err(|_| format!("{x}: use now, hour, day, cpu, memory, files, gpu, video or a number"))?,
                    }
                }
            }
            let r = report::report(&c.store, &c.now, when, only, t);
            if as_json {
                return Ok(serde_json::to_string_pretty(&json!({
                    "headline": r.headline,
                    "detail": r.detail,
                    "unusual": r.unusual.iter().map(row_json).collect::<Vec<_>>(),
                    "rest": r.rest.iter().take(n).map(row_json).collect::<Vec<_>>(),
                    "more": r.rest.len().saturating_sub(n),
                }))
                .map_err(|e| e.to_string())?);
            }
            let mut v = vec![r.headline.clone()];
            v.extend(r.unusual.iter().map(|x| format!("! {} {}", row(x), x.note).trim_end().to_string()));
            v.extend(r.rest.iter().take(n).map(row));
            if r.rest.len() > n {
                v.push(format!("and {} more", r.rest.len() - n));
            }
            Ok(v.join("\n"))
        }
        "look" => {
            let c = load();
            let r = report::report(&c.store, &c.now, Range::Now, None, t);
            if as_json {
                let items: Vec<_> = r
                    .look
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        json!({
                            "number": i + 1,
                            "name": l.name,
                            "key": l.advice.key,
                            "reason": l.advice.reason.id(),
                            "text": l.advice.text,
                            "todo": l.advice.todo,
                            "path": l.advice.path,
                        })
                    })
                    .collect();
                return Ok(serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?);
            }
            Ok(looks(&r))
        }
        "fine" => {
            let c = load();
            let r = report::report(&c.store, &c.now, Range::Now, None, t);
            let n: usize = need("a number from look")?.parse().map_err(|_| "fine needs a number from look")?;
            let l = n.checked_sub(1).and_then(|i| r.look.get(i)).ok_or(format!("look has no number {n}"))?;
            c.store.answer(&l.advice.about, l.advice.reason.id(), t).map_err(|e| e.to_string())?;
            Ok(format!("fine: {} [{}]", l.name, l.advice.reason.id()))
        }
        "unfine" => match load().store.unanswer().map_err(|e| e.to_string())? {
            Some(a) => Ok(format!("taken back: {} [{}]", a.about.split('|').next().unwrap_or_default(), a.reason)),
            None => Err("there is no answer to take back".into()),
        },
        "mute" => {
            let c = load();
            if w.len() < 2 {
                return Err("mute needs a name [hours]".into());
            }
            let (name_parts, hours) = if w.len() >= 3 {
                if let Ok(h) = w.last().unwrap().parse::<i64>() {
                    if h <= 0 {
                        return Err("hours must be positive".into());
                    }
                    (&w[1..w.len() - 1], Some(h))
                } else {
                    (&w[1..], None)
                }
            } else {
                (&w[1..], None)
            };
            let k = pick(&c, &name_parts.join(" "))?;
            let until = hours.map_or(0, |h| t + h * 3600);
            c.store.mute(&k, until, t).map_err(|e| e.to_string())?;
            let label = app_name(&c.store, &k);
            Ok(match hours {
                Some(h) => format!("snoozed: {label} for {h} hours"),
                None => format!("muted: {label}"),
            })
        }
        "unmute" => {
            let c = load();
            let name = need("a name")?;
            let k = pick(&c, &name).unwrap_or_else(|_| name.to_lowercase());
            if c.store.unmute(&k, t).map_err(|e| e.to_string())? {
                Ok(format!("unmuted: {}", app_name(&c.store, &k)))
            } else {
                Err(format!("{name} is not muted"))
            }
        }
        "mutes" => {
            let c = load();
            let list = c.store.mutes(t);
            if as_json {
                return Ok(serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?);
            }
            if list.is_empty() {
                return Ok("no muted apps".into());
            }
            Ok(list
                .iter()
                .map(|m| {
                    let when = if m.until == 0 { "muted".into() } else { format!("for {}", report::ago((m.until - t).max(0))) };
                    format!("{} [{}]: {when}", app_name(&c.store, &m.key), m.key)
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        "app" => {
            let c = load();
            let k = pick(&c, &need("a name")?)?;
            let base = baseline::usual(&c.store, t);
            let b = base.get(&k);
            let procs: Vec<_> = c.now.procs.iter().filter(|p| p.key == k).collect();
            if as_json {
                return Ok(serde_json::to_string_pretty(&json!({
                    "key": k,
                    "name": app_name(&c.store, &k),
                    "muted": c.store.is_muted(&k, t),
                    "description": catalog::find(&k).map(|e| json!({"maker": e.maker, "what": e.what, "busy": e.busy})),
                    "usual": b.map(|x| json!({"days": x.days, "p50": x.p50, "p90": x.p90})),
                    "procs": procs,
                }))
                .map_err(|e| e.to_string())?);
            }
            let mut v = vec![format!("{} [{k}]", app_name(&c.store, &k))];
            match catalog::find(&k) {
                Some(e) => v.push(format!("{} By {}. Busy: {}", e.what, e.maker, e.busy)),
                None => v.push("not described yet".into()),
            }
            if let Some(b) = b {
                v.push(format!("usually {}, {} (from {} days)", report::amount(0, b.p50[0]), report::amount(1, b.p50[1]), b.days));
            }
            if c.store.is_muted(&k, t) {
                v.push("alerts muted".into());
            }
            for p in procs {
                let svc = if p.services.is_empty() { String::new() } else { format!(" ({})", p.services.join(", ")) };
                v.push(format!("{} {}{svc}: {}\n  {}", p.pid, p.name, report::proc_line(p, t), if p.path.is_empty() { "no file" } else { &p.path }));
            }
            Ok(v.join("\n"))
        }
        "history" => {
            let c = load();
            if w.len() < 2 {
                return Err("history needs an app name (or pc) [cpu|memory|files|gpu|video] [hour|day|days]".into());
            }
            let mut what = CPU;
            let mut range = Range::Hour;
            let mut days = false;
            let mut name_parts = Vec::new();
            for x in &w[1..] {
                if let Some(m) = parse_metric(x) {
                    what = m;
                } else if x == "hour" {
                    range = Range::Hour;
                } else if x == "day" {
                    range = Range::Day;
                } else if x == "days" {
                    days = true;
                } else {
                    name_parts.push(x.as_str());
                }
            }
            let raw_name = name_parts.join(" ");
            if raw_name.is_empty() {
                return Err("history needs an app name (or pc)".into());
            }
            let (key, label) = if raw_name.eq_ignore_ascii_case("pc") || raw_name.eq_ignore_ascii_case("total") {
                (String::new(), "Whole computer".into())
            } else {
                let k = pick(&c, &raw_name)?;
                let l = app_name(&c.store, &k);
                (k, l)
            };
            if days {
                if key.is_empty() {
                    return Err("days needs one app, not pc".into());
                }
                let d = baseline::daily(&c.store, &key, what, t);
                if as_json {
                    let rows: Vec<_> = d.iter().map(|(day, v)| json!({"day": day, "value": v})).collect();
                    return Ok(serde_json::to_string_pretty(&json!({
                        "key": key,
                        "name": label,
                        "metric": report::metric_name(what),
                        "days": rows,
                    }))
                    .map_err(|e| e.to_string())?);
                }
                if d.iter().all(|(_, v)| v.is_none()) {
                    return Ok(format!("{label}: no daily history yet"));
                }
                let lines: Vec<String> = d
                    .iter()
                    .enumerate()
                    .map(|(i, (_, v))| {
                        let ago = d.len() - 1 - i;
                        let when = match ago {
                            0 => "today".to_string(),
                            1 => "yesterday".to_string(),
                            n => format!("{n} days ago"),
                        };
                        match v {
                            Some(v) => format!("{when}: {}", report::amount(what, *v)),
                            None => format!("{when}: none"),
                        }
                    })
                    .collect();
                return Ok(format!("{label} ({}):\n{}", report::metric_name(what), lines.join("\n")));
            }
            let pts = baseline::series(&c.store, &key, what, range, t);
            let vals: Vec<f32> = pts.iter().map(|(_, v)| *v).collect();
            let spark = baseline::sparkline(&vals, 40);
            let peak = vals.iter().copied().fold(0.0f32, f32::max);
            let avg = if vals.is_empty() { 0.0 } else { vals.iter().sum::<f32>() / vals.len() as f32 };
            let base = baseline::usual(&c.store, t);
            let usual_p50 = base.get(&key).filter(|b| b.p90[what].is_finite()).map(|b| b.p50[what]);
            if as_json {
                return Ok(serde_json::to_string_pretty(&json!({
                    "key": key,
                    "name": label,
                    "metric": report::metric_name(what),
                    "points": pts.len(),
                    "avg": avg,
                    "peak": peak,
                    "usual": usual_p50,
                    "sparkline": spark,
                }))
                .map_err(|e| e.to_string())?);
            }
            if pts.is_empty() {
                return Ok(format!("{label}: no history in that range yet"));
            }
            let usual_txt = usual_p50.map_or(String::new(), |u| format!(", usually {}", report::amount(what, u)));
            Ok(format!(
                "{label} ({}, {}–{}):\n{spark}\navg {}, peak {}{usual_txt}",
                report::metric_name(what),
                report::clock(pts.first().unwrap().0, c.store.offset),
                report::clock(pts.last().unwrap().0, c.store.offset),
                report::amount(what, avg),
                report::amount(what, peak),
            ))
        }
        "autostart" => {
            let list = os::startup::list();
            if as_json {
                return Ok(serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?);
            }
            if list.is_empty() {
                return Ok("no startup entries found".into());
            }
            Ok(list
                .iter()
                .map(|e| {
                    if e.path.is_empty() {
                        format!("{} [{}]", e.name, e.scope)
                    } else {
                        format!("{} [{}]: {}", e.name, e.scope, e.path)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        "summary" => {
            let c = load();
            let s = baseline::today_summary(&c.store, t);
            if as_json {
                let shifts: Vec<_> = s
                    .shifts
                    .iter()
                    .map(|x| {
                        json!({
                            "key": x.key,
                            "name": app_name(&c.store, &x.key),
                            "metric": report::metric_name(x.what),
                            "today": x.today,
                            "usually": x.usually,
                            "ratio": x.ratio,
                        })
                    })
                    .collect();
                return Ok(serde_json::to_string_pretty(&json!({
                    "minutes_today": s.minutes_today,
                    "apps_today": s.apps_today,
                    "days_learned": s.days_learned,
                    "total_hours_learned": s.total_hours_learned,
                    "unusual_24h": s.unusual_24h,
                    "shifts": shifts,
                }))
                .map_err(|e| e.to_string())?);
            }
            let mut out = vec![format!(
                "Today: {} minutes measured, {} apps seen, {} earlier days learned ({:.1} hours total), {} above usual in last 24h",
                s.minutes_today, s.apps_today, s.days_learned, s.total_hours_learned, s.unusual_24h
            )];
            if s.shifts.is_empty() {
                out.push("No big shifts compared with earlier days.".into());
            } else {
                for x in &s.shifts {
                    out.push(format!(
                        "- {}: {} today vs {} usually ({:.1}x)",
                        app_name(&c.store, &x.key),
                        report::amount(x.what, x.today),
                        report::amount(x.what, x.usually),
                        x.ratio
                    ));
                }
            }
            Ok(out.join("\n"))
        }
        "export" => {
            let c = load();
            let range = match arg(1) {
                Some("hour") => Range::Hour,
                Some("day") => Range::Day,
                None | Some("now") => Range::Now,
                Some(x) => return Err(format!("{x}: use now, hour or day")),
            };
            if as_json {
                let r = report::report(&c.store, &c.now, range, None, t);
                return Ok(serde_json::to_string_pretty(&json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "os": os::OS_NAME,
                    "headline": r.headline,
                    "detail": r.detail,
                    "total": c.now.total,
                    "mem_total_mb": c.now.mem_total,
                    "unusual": r.unusual.iter().map(row_json).collect::<Vec<_>>(),
                    "worth_a_look": r.look.iter().map(|l| json!({"name": l.name, "reason": l.advice.reason.id(), "text": l.advice.text})).collect::<Vec<_>>(),
                    "top": r.rest.iter().take(10).map(row_json).collect::<Vec<_>>(),
                }))
                .map_err(|e| e.to_string())?);
            }
            Ok(report::plain_export(&c.store, &c.now, range, t))
        }
        "describe" => {
            let c = load();
            let k = pick(&c, &need("a name")?)?;
            Ok(catalog::template(&k, c.store.seen.get(&k).map_or("", |s| &s.label)).trim_end().into())
        }
        "startup" => {
            match arg(1) {
                None => {}
                Some("on") => shell::set_starts_with_os(true)?,
                Some("off") => shell::set_starts_with_os(false)?,
                Some(x) => return Err(format!("{x}: use on or off")),
            }
            Ok(format!("{}: {}", os::STARTUP_LABEL.to_lowercase(), if shell::starts_with_os() { "on" } else { "off" }))
        }
        "notify" => {
            let mut s = Settings::load(&dir);
            match arg(1) {
                None => {}
                Some("on") => {
                    s.notify = true;
                    s.save(&dir).map_err(|e| e.to_string())?;
                }
                Some("off") => {
                    s.notify = false;
                    s.save(&dir).map_err(|e| e.to_string())?;
                }
                Some(x) => return Err(format!("{x}: use on or off")),
            }
            Ok(format!("notify: {}", if s.notify { "on" } else { "off" }))
        }
        "theme" => {
            let mut s = Settings::load(&dir);
            match arg(1) {
                None => {}
                Some("system") => {
                    s.theme = ThemeChoice::System;
                    s.save(&dir).map_err(|e| e.to_string())?;
                }
                Some("light") => {
                    s.theme = ThemeChoice::Light;
                    s.save(&dir).map_err(|e| e.to_string())?;
                }
                Some("dark") => {
                    s.theme = ThemeChoice::Dark;
                    s.save(&dir).map_err(|e| e.to_string())?;
                }
                Some(x) => return Err(format!("{x}: use system, light or dark")),
            }
            Ok(format!("theme: {:?}", s.theme).to_lowercase())
        }
        "start" => {
            usual::gui::start_recorder();
            wait_for(true)
        }
        "stop" => {
            if shell::is_running("recorder") {
                recorder::leave(&dir, recorder::ask::STOP)?;
            }
            wait_for(false)
        }
        "process" => {
            let pid: u32 = need("a process id")?
                .trim()
                .parse()
                .map_err(|_| "process needs a number".to_string())?;
            shell::open_process(pid);
            Ok(format!("opened {} for process {pid}", os::TASK_MANAGER_NAME))
        }
        "open" => {
            if w.len() > 1 {
                let c = load();
                let k = pick(&c, &w[1..].join(" "))?;
                recorder::request_open_app(&dir, &k).map_err(|e| e.to_string())?;
                if usual::test_dir().is_none() {
                    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(os::APP_BIN);
                    std::process::Command::new(exe).spawn().map_err(|e| e.to_string())?;
                }
                return Ok(format!("opened on {}", app_name(&c.store, &k)));
            }
            let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(os::APP_BIN);
            std::process::Command::new(exe).spawn().map_err(|e| e.to_string())?;
            Ok("opened".into())
        }
        "updates" => {
            const URL: &str = "https://github.com/apmlabsdev/usual/releases/latest";
            match arg(1) {
                None => Ok(format!("Usual {} ({}) — {URL}", env!("CARGO_PKG_VERSION"), os::OS_NAME)),
                Some("open") => {
                    shell::open_page(URL);
                    Ok(format!("opened {URL}"))
                }
                Some(x) => Err(format!("{x}: use updates or updates open")),
            }
        }
        "clear" => {
            if arg(1) != Some("yes") {
                return Err("this deletes everything it learned; write: clear yes".into());
            }
            recorder::clear(&dir).map(|_| "deleted".into())
        }
        "wait" => {
            let s: f32 = need("seconds")?.parse().map_err(|_| "wait needs seconds")?;
            std::thread::sleep(std::time::Duration::from_secs_f32(s.clamp(0.0, 3600.0)));
            Ok(String::new())
        }
        x => Err(format!("unknown command {x}; try help")),
    }
}

fn wait_for(on: bool) -> Result<String, String> {
    for _ in 0..100 {
        if shell::is_running("recorder") == on {
            return Ok(if on { "measuring" } else { "stopped" }.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(format!("the recorder did not {}", if on { "start" } else { "stop" }))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let script = if !args.is_empty() {
        // One command from the arguments; keep words with spaces together.
        args.iter()
            .map(|a| if a.contains(char::is_whitespace) && args.len() > 1 { format!("\"{a}\"") } else { a.clone() })
            .collect::<Vec<_>>()
            .join(" ")
    } else if std::io::stdin().is_terminal() {
        "help".into()
    } else {
        let mut s = String::new();
        let _ = std::io::stdin().read_to_string(&mut s);
        s
    };
    for (i, line) in script.lines().enumerate() {
        match run(line) {
            Ok(s) if s.is_empty() => {}
            Ok(s) => println!("{s}"),
            Err(e) => {
                eprintln!("error at line {} ({}): {e}", i + 1, line.trim());
                std::process::exit(1);
            }
        }
    }
    if script.trim_start().starts_with("state") && Store::read_now(&usual::data_dir()).is_none() {
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_line_into_words() {
        assert_eq!(words("app \"Adobe Premiere\" # note").unwrap(), ["app", "Adobe Premiere"]);
        assert!(words("# only a comment").unwrap().is_empty());
        assert!(words("app \"x").is_err());
    }

    #[test]
    fn parses_all_metrics() {
        assert_eq!(parse_metric("cpu"), Some(CPU));
        assert_eq!(parse_metric("memory"), Some(MEM));
        assert_eq!(parse_metric("files"), Some(IO));
        assert_eq!(parse_metric("gpu"), Some(GPU));
        assert_eq!(parse_metric("video"), Some(VMEM));
        assert_eq!(parse_metric("unknown"), None);
    }

    #[test]
    fn drives_new_commands_in_isolated_dir() {
        let dir = std::env::temp_dir().join(format!("usual-ctl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("USUAL_DATA_DIR", &dir);

        assert_eq!(run("notify").unwrap(), "notify: off");
        assert_eq!(run("notify on").unwrap(), "notify: on");
        assert_eq!(run("theme dark").unwrap(), "theme: dark");
        assert_eq!(run("mutes").unwrap(), "no muted apps");

        let t = now();
        let mut s = Store::new(dir.clone(), 0);
        let apps = std::collections::HashMap::from([("onedrive.exe".to_string(), [22.0, 300.0, 5.0, 0.0, 0.0])]);
        for i in (0..10).rev() {
            s.add_minute(t - i * 60, [50.0, 8000.0, 5.0, 0.0, 0.0], &apps);
            s.save_minute().unwrap();
        }
        s.save(t).unwrap();

        assert!(run("mute onedrive 24").unwrap().contains("snoozed"));
        assert!(run("mutes").unwrap().contains("OneDrive"));
        assert!(run("unmute onedrive").unwrap().contains("unmuted"));
        assert!(run("history onedrive cpu hour").unwrap().contains("OneDrive"));
        let days = run("history onedrive cpu days").unwrap();
        assert!(days.contains("today:") && days.contains("yesterday: none"), "{days}");
        assert!(run("history onedrive cpu days --json").unwrap().contains("\"days\""));
        assert!(run("history pc cpu days").is_err());
        assert!(run("summary --json").unwrap().contains("minutes_today"));
        assert!(run("export --json").unwrap().contains("headline"));
        assert!(run("updates").unwrap().contains("releases/latest"));
        assert_eq!(run("process 4321").unwrap(), format!("opened {} for process 4321", os::TASK_MANAGER_NAME));
        assert_eq!(std::fs::read_to_string(dir.join("opened-process")).unwrap(), "4321");
        assert!(run("process").is_err());
        assert!(run("process fast").is_err());
        assert!(run("open onedrive").unwrap().contains("OneDrive"));
        assert_eq!(recorder::take_open_app(&dir).as_deref(), Some("onedrive.exe"));
        std::fs::write(
            dir.join("startup.txt"),
            "Spotify\tC:\\Spotify\\Spotify.exe\tyou\nDiscord\t\tall users\n",
        )
        .unwrap();
        let auto = run("autostart").unwrap();
        assert!(auto.contains("Spotify [you]: C:\\Spotify\\Spotify.exe"), "{auto}");
        assert!(auto.contains("Discord [all users]"), "{auto}");
        let auto_json = run("autostart --json").unwrap();
        assert!(auto_json.contains("\"name\": \"Spotify\"") && auto_json.contains("\"scope\": \"you\""), "{auto_json}");

        std::env::remove_var("USUAL_DATA_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
