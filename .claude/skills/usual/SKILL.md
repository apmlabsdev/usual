---
name: usual
description: Drive the Usual app from a terminal with usual-ctl (state, apps above usual, "worth a look", history, start/stop) instead of clicking.
---
`cargo build --release`, then `target/release/usual-ctl.exe <command>`, or a script on standard input, one command per line. It reads the app's files; there is no port.

Always set `USUAL_DATA_DIR` to a test folder first, so the person's real history and startup switch stay untouched.

- `state`, `apps [now|hour|day] [cpu|memory|video] [count]`, `look`, `app <name>`, `describe <name>`
- `fine <number from look>`, `unfine`, `startup [on|off]`, `clear yes`
- `start`, `stop`, `open`, `wait <seconds>`, `help`
- exit code: 0 done, 1 stopped at an error, 2 nothing measured yet

Invented history: `cargo run --example seed -- <folder> demo`. A real load: `cargo run --example burn -- <threads> <seconds>`. Pictures of the window: `cargo run --example shot -- <folder> shot:main click:300,340 shot:open`.
