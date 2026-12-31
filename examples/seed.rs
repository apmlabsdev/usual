//! Writes invented history into a test folder: `seed <folder> [demo]`.
//! Four earlier days, so the app may compare. With `demo`, also an invented last day and reading.
use std::collections::HashMap;

use usual::history::{self, Now, Proc, Store, Use, DAY};
use usual::os::{self, Sign};

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("folder"));
    let demo = std::env::args().nth(2).as_deref() == Some("demo");
    let offset = os::system::local_offset();
    let t = usual::now() / 60 * 60;
    let mut s = Store::new(dir.clone(), offset);
    let usually: Vec<(&str, Use)> = vec![
        ("burn.exe", [1.0, 5.0, 0.0, 0.0, 0.0]),
        ("onedrive.exe", [1.0, 280.0, 0.1, 0.0, 0.0]),
        ("chrome.exe", [3.0, 3000.0, 0.2, 2.0, 420.0]),
        ("adobe premiere pro.exe", [85.0, 4200.0, 30.0, 35.0, 2100.0]),
        ("explorer.exe", [0.5, 240.0, 0.0, 1.0, 0.0]),
        ("dwm.exe", [1.0, 160.0, 0.0, 6.0, 310.0]),
        ("msmpeng.exe", [1.0, 260.0, 0.3, 0.0, 0.0]),
        ("ms-teams.exe", [1.0, 700.0, 0.0, 0.0, 0.0]),
        ("oldtool.exe", [0.1, 40.0, 0.0, 0.0, 0.0]),
    ];
    for d in 1..=4 {
        for m in 0..120 {
            // A little variety, so the numbers are not all the same.
            let wave = 1.0 + 0.15 * ((m as f32) * 0.7).sin();
            let apps: HashMap<String, Use> = usually.iter().map(|(k, u)| (k.to_string(), u.map(|v| v * wave))).collect();
            s.add_minute(t - d * DAY - m * 60, [30.0, 9000.0, 1.0, 5.0, 0.0], &apps);
            s.save_minute().unwrap();
        }
    }
    for (k, l) in [("oldtool.exe", "Old Tool"), ("burn.exe", "burn")] {
        s.seen.get_mut(k).unwrap().label = l.into();
    }
    if demo {
        for m in (0..600).rev() {
            let hot = m < 40;
            let apps: HashMap<String, Use> = [
                ("onedrive.exe", [if hot { 22.0 } else { 1.0 }, 300.0, 4.0, 0.0, 0.0]),
                ("chrome.exe", [2.0, if m < 300 { 9216.0 } else { 3000.0 }, 0.2, 2.0, 420.0]),
                ("adobe premiere pro.exe", [if hot { 55.0 } else { 86.0 }, 4200.0, 30.0, 35.0, 2100.0]),
                ("explorer.exe", [0.5, 240.0, 0.0, 1.0, 0.0]),
                ("dwm.exe", [1.0, 160.0, 0.0, 6.0, 310.0]),
                ("node.exe", [0.3, 1229.0, 0.0, 0.0, 0.0]),
                ("oldtool.exe", [0.1, 40.0, 0.0, 0.0, 0.0]),
            ].into_iter().map(|(k, u)| (k.to_string(), u)).collect();
            s.add_minute(t - m * 60, [if hot { 97.0 } else { 90.0 }, 17000.0, 34.0, 44.0, 2900.0], &apps);
            s.save_minute().unwrap();
        }
        let p = |pid, name: &str, path: &str, days: i64, usage: Use| Proc {
            pid, name: name.into(), path: path.into(), start: t - days * DAY - 900, key: name.to_lowercase(), usage,
            sign: Sign::Signed, online: true, ..Default::default()
        };
        let mut procs = vec![
            p(100, "OneDrive.exe", "C:\\Program Files\\Microsoft OneDrive\\OneDrive.exe", 0, [22.0, 300.0, 4.0, 0.0, 0.0]),
            p(300, "Adobe Premiere Pro.exe", "C:\\Program Files\\Adobe\\Adobe Premiere Pro.exe", 0, [55.0, 4200.0, 30.0, 35.0, 2100.0]),
            p(400, "explorer.exe", "C:\\Windows\\explorer.exe", 5, [0.5, 240.0, 0.0, 1.0, 0.0]),
            p(500, "dwm.exe", "C:\\Windows\\System32\\dwm.exe", 5, [1.0, 160.0, 0.0, 6.0, 310.0]),
            p(600, "node.exe", "C:\\Program Files\\nodejs\\node.exe", 3, [0.3, 1229.0, 0.0, 0.0, 0.0]),
            Proc { sign: Sign::Unsigned, ..p(700, "OldTool.exe", "C:\\Tools\\OldTool.exe", 0, [0.1, 40.0, 0.0, 0.0, 0.0]) },
        ];
        procs.extend((0..34).map(|i| p(200 + i, "chrome.exe", "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe", 0, [0.1, 271.0, 0.0, 0.1, 12.0])));
        history::write(&dir.join("now.json"), &Now { t: usual::now(), version: env!("CARGO_PKG_VERSION").into(), total: [97.0, 17000.0, 34.0, 44.0, 2900.0], mem_total: 32600.0, vmem_total: 8188.0, gpu_available: true, procs }).unwrap();
    }
    for (d, day) in &s.days {
        history::write(&dir.join("days").join(format!("{d}.json")), day).unwrap();
    }
    history::write(&dir.join("seen.json"), &s.seen).unwrap();
    let startup = [
        ("OneDrive", "C:\\Program Files\\Microsoft OneDrive\\OneDrive.exe", "you"),
        ("Google Chrome", "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe", "you"),
        ("Adobe Premiere Pro", "C:\\Program Files\\Adobe\\Adobe Premiere Pro.exe", "you"),
        ("Node.js", "C:\\Program Files\\nodejs\\node.exe", "you"),
        ("Steam", "C:\\Program Files (x86)\\Steam\\steam.exe", "you"),
        ("Discord", "", "you"),
        ("SteelSeries GG", "C:\\Program Files\\SteelSeries\\GG\\SteelSeriesGGEZ.exe", "all users"),
    ];
    let text: String = startup.iter().map(|(n, p, s)| format!("{n}\t{p}\t{s}\n")).collect();
    std::fs::write(dir.join("startup.txt"), text).unwrap();
}
