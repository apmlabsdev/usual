---
name: usual
description: Drive the Usual app from a terminal with usual-ctl (state, apps above usual, "worth a look", history, summary, mutes, export, start/stop) instead of clicking.
---
`cargo build --release`, then `target/release/usual-ctl <command>` (`usual-ctl.exe` on Windows), or a script on standard input, one command per line. It reads the app's files; there is no port.

Always set `USUAL_DATA_DIR` to a test folder first, so the person's real history and startup switch stay untouched.

- `state [--json]`, `apps [now|hour|day] [cpu|memory|files|gpu|video] [count] [--json]`, `look [--json]`, `app <name> [--json]`, `describe <name>`
- `history <name|pc> [cpu|memory|files|gpu|video] [hour|day|days] [--json]` (`days` = 14 daily usual levels, app only), `summary [--json]`, `export [now|hour|day] [--json]`
- `autostart [--json]`, `fine <number from look>`, `unfine`, `mute <name> [hours]`, `unmute <name>`, `mutes`
- `startup [on|off]`, `notify [on|off]`, `theme [system|light|dark]`, `clear yes`
- `start`, `stop`, `open [app]`, `process <pid>`, `updates [open]`, `wait <seconds>`, `help`
- exit code: 0 done, 1 stopped at an error, 2 nothing measured yet

Invented history: `cargo run --example seed -- <folder> demo`. A real load: `cargo run --example burn -- <threads> <seconds>`. Pictures of the window: `cargo run --example shot -- <folder> shot:main click:300,340 shot:open`.
