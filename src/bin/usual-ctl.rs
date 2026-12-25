//! Usual from a terminal. Reads the same files as the window; opens no port.
use std::io::{IsTerminal, Read};

use usual::history::{Now, Store, CPU, MEM, VMEM};
use usual::report::{self, app_name, Report, Row};
use usual::usual::Range;
use usual::win::shell;
use usual::{catalog, now, recorder};

const HELP: &str = "\
usual-ctl: one command per line, from the arguments or from standard input.
  state                 the PC in a few lines
  apps [now|hour|day] [cpu|memory|video] [count]
                        what is above usual, then the busiest (default: now, all kinds, 15)
  look                  what is worth a look, numbered
  fine <number>         answer \"It's fine\"
  unfine                take back the last answer
  app <name>            one app: what it is, its processes, files and publishers
  describe <name>       a template for the public list of apps
  startup [on|off]      start with Windows
  start | stop          start or stop measuring
  open                  open the window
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
    Ctx { store: Store::load(dir, usual::win::system::local_offset(), now()), now: now_file }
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

fn row(r: &Row) -> String {
    let parts = if r.procs > 1 { format!(" ({} parts)", r.procs) } else { String::new() };
    let usually = if r.usually.is_empty() { String::new() } else { format!(", {}", r.usually) };
    format!("{}{parts}: {}{usually}", r.name, r.value)
}

fn looks(r: &Report) -> String {
    if r.look.is_empty() {
        return "nothing worth a look".into();
    }
    r.look.iter().enumerate().map(|(i, l)| format!("{}. {} {} [{}] {}", i + 1, l.name, l.advice.text, l.advice.reason.id(), l.advice.path))
        .collect::<Vec<_>>().join("\n")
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
    let w = words(line)?;
    let Some(cmd) = w.first() else { return Ok(String::new()) };
    let arg = |i: usize| w.get(i).map(|s| s.as_str());
    let need = |what: &str| arg(1).map(|_| w[1..].join(" ")).ok_or(format!("{cmd} needs {what}"));
    let dir = usual::data_dir();
    let t = now();
    match cmd.as_str() {
        "help" => Ok(HELP.into()),
        "state" => {
            let c = load();
            let r = report::report(&c.store, &c.now, Range::Now, None, t);
            let [cpu, mem, _, gpu, vmem] = c.now.total;
            let on = if shell::is_running("recorder") { "measuring" } else { "not measuring" };
            let mut s = format!("{on}, last reading: {}\n{cpu:.0}% CPU, {:.1} of {:.1} GB memory, {gpu:.0}% graphics, {} video memory, {} processes, {} minutes kept\n{}",
                if c.now.t > 0 { report::ago(t - c.now.t) + " ago" } else { "none".into() }, mem / 1024.0, c.now.mem_total / 1024.0,
                report::video_memory(vmem, c.now.vmem_total),
                c.now.procs.len(), c.store.minutes.len(), r.headline);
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
                match x.as_str() {
                    "now" => when = Range::Now,
                    "hour" => when = Range::Hour,
                    "day" => when = Range::Day,
                    "cpu" => only = Some(CPU),
                    "memory" => only = Some(MEM),
                    "video" => only = Some(VMEM),
                    x => n = x.parse().map_err(|_| format!("{x}: use now, hour, day, cpu, memory, video or a number"))?,
                }
            }
            let r = report::report(&c.store, &c.now, when, only, t);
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
            Ok(looks(&report::report(&c.store, &c.now, Range::Now, None, t)))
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
        "app" => {
            let c = load();
            let k = pick(&c, &need("a name")?)?;
            let mut v = vec![format!("{} [{k}]", app_name(&c.store, &k))];
            match catalog::find(&k) {
                Some(e) => v.push(format!("{} By {}. Busy: {}", e.what, e.maker, e.busy)),
                None => v.push("not described yet".into()),
            }
            if let Some(b) = usual::usual::usual(&c.store, t).get(&k) {
                v.push(format!("usually {}, {}", report::amount(0, b.p50[0]), report::amount(1, b.p50[1])));
            }
            for p in c.now.procs.iter().filter(|p| p.key == k) {
                let svc = if p.services.is_empty() { String::new() } else { format!(" ({})", p.services.join(", ")) };
                v.push(format!("{} {}{svc}: {}\n  {}", p.pid, p.name, report::proc_line(p, t), if p.path.is_empty() { "no file" } else { &p.path }));
            }
            Ok(v.join("\n"))
        }
        "describe" => {
            let c = load();
            let k = pick(&c, &need("a name")?)?;
            Ok(catalog::template(&k, c.store.seen.get(&k).map_or("", |s| &s.label)).trim_end().into())
        }
        "startup" => {
            match arg(1) {
                None => {}
                Some("on") => shell::set_starts_with_windows(true)?,
                Some("off") => shell::set_starts_with_windows(false)?,
                Some(x) => return Err(format!("{x}: use on or off")),
            }
            Ok(format!("start with Windows: {}", if shell::starts_with_windows() { "on" } else { "off" }))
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
        "open" => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("usual.exe");
            std::process::Command::new(exe).spawn().map_err(|e| e.to_string())?;
            Ok("opened".into())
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
        args.iter().map(|a| if a.contains(char::is_whitespace) && args.len() > 1 { format!("\"{a}\"") } else { a.clone() })
            .collect::<Vec<_>>().join(" ")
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

#[test]
fn splits_a_line_into_words() {
    assert_eq!(words("app \"Adobe Premiere\" # note").unwrap(), ["app", "Adobe Premiere"]);
    assert!(words("# only a comment").unwrap().is_empty());
    assert!(words("app \"x").is_err());
}
