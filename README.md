<div align="center">

<img src="docs/img/icon.png" width="88" alt="">

# Usual

**What is different about your computer today?**

A small app for **Windows, macOS, and Linux** that learns what each program normally uses on *your* machine<br>
and tells you, in plain words, when something uses more.

[![check](https://github.com/apmlabsdev/usual/actions/workflows/check.yml/badge.svg)](https://github.com/apmlabsdev/usual/actions/workflows/check.yml)
[![license: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

[**Download**](https://github.com/apmlabsdev/usual/releases/latest) · [How it works](docs/how-it-works.md) · [Describe an app](#describe-an-app-no-code-needed)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/window-dark.png">
  <img src="docs/img/window-light.png" width="620" alt="The Usual window. Google Chrome uses 9.0 GB of memory, usually 2.9 GB. OneDrive uses 22% of the processor, usually 1%.">
</picture>

<sub>Pictures use invented numbers.</sub>

</div>

## Why

Your render took 30 minutes last week and takes 55 today. Task Manager and Activity Monitor show what is big. They do not show what is *different*.

Usual does. It runs quietly in the background and compares each app only with itself, on your computer:

> **OneDrive:** 22% CPU, usually 1%<br>
> **Premiere Pro:** 55% CPU, usually 84% when busy

Click any app to see its live timeline with a dashed "usual" line, the last 14 days' usual level, its processes, and plain-English explanation. From a process, open Task Manager (or Activity Monitor / System Monitor) with one click; its process id is copied along. Settings also lists what starts with the computer and what each item usually uses. It also asks about things that look odd or forgotten: *"Node.js has been running for 3 days and uses 1.2 GB. Still need it?"* Say "It's fine", snooze it for 24 hours, or mute alerts for noisy tools anytime.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/processor-dark.png">
  <img src="docs/img/processor-light.png" width="560" alt="The same window showing only processor use, the busiest app first.">
</picture>

<sub>Filter by processor, memory, files, graphics or video memory — now, over the last hour, or over the last day.</sub>
</div>

## Install

Download the archive for your system from the [latest release](https://github.com/apmlabsdev/usual/releases/latest):

- **Windows (x64):** `usual-windows-x64.zip` — unzip anywhere and run `usual.exe`.
- **macOS (Apple Silicon / Intel):** `usual-macos-arm64.tar.gz` or `usual-macos-x64.tar.gz` — extract and run `./usual`.
- **Linux (x64):** `usual-linux-x64.tar.gz` — extract and run `./usual`.

No installer, no admin rights, no account. **The comparison starts after 3 earlier days with data.** Until then you see what each app uses.

The binaries are not notarized/signed yet, so your OS may warn on first launch. Every release archive is built by GitHub from this code and can be verified with:

```
gh attestation verify <archive> --repo apmlabsdev/usual
```

To update, download the new archive and run the new binary (or replace the old one). Your history, baselines, settings, and "It's fine" answers live in your local data folder and are preserved automatically — if an older version is still running, the new one asks it to save and takes over cleanly.

To remove Usual, turn off startup and press **Delete history** in Settings, stop measuring (`usual-ctl stop` or Quit from the tray icon), then delete the folder.

## It never connects to the internet

- There is no networking code in the program, and [a test](tests/offline.rs) fails on Windows, macOS, and Linux if any appears.
- It reads the connection table the OS already keeps, to say which apps are connected. It opens none itself and saves no addresses.
- What it learns stays locally (`%LOCALAPPDATA%\APM Labs\Usual` on Windows, `~/Library/Application Support/APM Labs/Usual` on macOS, `~/.local/share/usual` on Linux). No window titles, no commands. One button deletes it all.
- It cannot update itself. Links in Settings open in your browser only when you click them.

<details>
<summary>Exactly what it keeps, and for how long</summary>

| What | How long |
|---|---|
| Use by the minute, per app | up to 2 days |
| A summary per day, per app | 14 days |
| Names of apps | 90 days after they last ran |
| File locations and whether the file has a publisher | as long as the program is installed |
| Your "It's fine" answers and muted apps | until you delete them |

</details>

## What it does not do

- It is not an antivirus. It asks questions, it does not give verdicts.
- It does not close, clean or "optimize" anything.
- It cannot see heat, or that today's project is simply heavier. When it finds nothing, it says so.
- It learns only while it runs.

## Terminal & scripting (`usual-ctl`)

Every feature also works from the terminal, with optional `--json` output for scripts and status bars:

```
usual-ctl state --json
usual-ctl apps day memory
usual-ctl history chrome memory day
usual-ctl history chrome memory days
usual-ctl autostart
usual-ctl summary
usual-ctl mute chrome 24
usual-ctl export
```

## Describe an app, no code needed

Most people do not know what `RuntimeBroker.exe`, `mds_stores`, or `pipewire` is. Each file in [`processes/`](processes) explains one app in plain words:

```toml
match = ["OneDrive.exe"]
name = "OneDrive"
maker = "Microsoft"
what = "Keeps your files in step with Microsoft's cloud."
busy = "While many or large files sync."
```

Is one missing? [Fill in this form](https://github.com/apmlabsdev/usual/issues/new?template=describe-an-app.yml), or add the file yourself in a pull request. It ships with the next version, for everyone.

## Build it yourself

You need [Rust](https://rustup.rs/). On Debian/Ubuntu Linux, also install X11/Wayland/GL dev headers (`libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev libgl1-mesa-dev libegl1-mesa-dev pkg-config`).

```
git clone https://github.com/apmlabsdev/usual
cd usual
cargo build --release
cargo test
```

`usual` is the app. `usual-ctl` does the same from a terminal: try `usual-ctl help`. Start with [CONTRIBUTING.md](CONTRIBUTING.md) and [how it works](docs/how-it-works.md).

---

Made by [APM Labs](https://apmlabs.dev/). [MIT license](LICENSE).
