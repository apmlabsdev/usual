# How it works

```mermaid
flowchart LR
  OS[OS facts: processes, services,<br>graphics counters, connection table] -->|every 5 s| R[Recorder<br>usual --background]
  R -->|one average per minute| F[(Files in the data folder)]
  F --> V[Window<br>usual --window]
  F --> C[usual-ctl]
  V -->|It's fine, mute, delete, stop| F
```

The recorder is the only one that writes history. The window is a separate process, so the part that always runs stays small.

| Part | File |
|---|---|
| Platform layer (Windows, macOS, Linux) | `src/os/`, `src/win/` |
| Which processes are one app | `src/apps.rs` |
| What is remembered, settings & mutes | `src/history.rs` |
| What is usual, time series, daily shifts & limits | `src/usual.rs` |
| "Worth a look" | `src/advice.rs` |
| Sentences, numbers & plain-text export | `src/report.rs` |
| Recorder, tray/daemon, window, command tool | `src/recorder.rs`, `src/tray.rs`, `src/gui.rs`, `src/bin/usual-ctl.rs` |

## Rules

- **Usual** is the middle value of the last 14 days, without today, counted only while the app ran. It needs 3 such days.
- **Above usual** means over twice the level the app stays under 90% of the time, for 5 minutes in a row, and over 5% CPU, 500 MB, 20 MB/s of files, 15% graphics or 500 MB of video memory.
- **Gets less than usual** appears only while the processor is over 85% full and the app gets under 75% of what it usually gets while working. It says what is seen, not why.
- **Worth a look** shows at most 3 questions. "It's fine" silences that question for that app, or for that exact file when the file is the question. When the file is replaced, it asks again.
- **Snooze & mute** lets you silence "above usual" alerts for an app for 24 hours (or until unmuted) without deleting its history.
- **Notifications** are off by default. When turned on in Settings (or via `usual-ctl notify on`), Usual sends at most one desktop notice per app every 4 hours. On Windows, clicking a notice opens the window on that app.
- **Opening a process** uses the system's own task manager (Task Manager, Activity Monitor, or System Monitor) and copies the process id to the clipboard. The managers have no way to open with a row selected; on Windows Task Manager also runs with higher rights than Usual, so the id is what links the two windows.
- **Each app's details** show its minute-by-minute chart, its processes, and the last 14 days' usual level as one bar per day.
- **Starts with the computer** lists the startup entries Usual can read (Windows Run keys and Startup folders, macOS LaunchAgents, Linux autostart files) with what each usually uses, when Usual has seen it. It only shows them and never changes them. `usual-ctl autostart` prints the same list; `usual-ctl history <app> days` prints the same 14 daily levels as the bars.

## Platform notes

### Windows
- Process paths come from `NtQuerySystemInformation`, class 88 (with a documented `QueryFullProcessImageNameW` fallback).
- Signatures are checked offline via `WinVerifyTrust` and signed catalogs (`WTD_CACHE_ONLY_URL_RETRIEVAL`). Store apps in `Program Files\WindowsApps` are trusted when their package signature exists.
- Video memory is what the app keeps on the graphics card (or shared memory when graphics borrow system memory).
- Data lives in `%LOCALAPPDATA%\APM Labs\Usual`.

### macOS
- Process metrics come directly from `libproc` (`proc_listallpids`, `proc_pidinfo`, `proc_pid_rusage`) and Mach/sysctl (`host_statistics`, `host_statistics64`, `hw.memsize`) with no admin rights.
- Helper processes inside an `.app` bundle (such as browser renderers) are grouped under the outer `.app` name.
- Signatures are verified offline with `/usr/bin/codesign --verify` (ad-hoc binaries count as unsigned).
- Connections are read locally via `/usr/sbin/lsof -nP -iTCP -sTCP:ESTABLISHED` (DNS/port lookups disabled) without opening sockets.
- Per-process GPU counters are not exposed by macOS without private APIs, so graphics tiles hide automatically.
- Autostart uses a LaunchAgent in `~/Library/LaunchAgents/dev.apmlabs.usual.plist`. Data lives in `~/Library/Application Support/APM Labs/Usual`.

### Linux
- Process metrics, memory, CPU, disk I/O, and established TCP connections are read directly from `/proc` (and DRM GPU counters from `/sys/class/drm` when exposed by the driver), with no root rights and no sockets opened.
- Because Linux packages are verified by the distro package manager rather than per-binary Authenticode signatures, regular system/user binaries report "publisher: can't check" instead of creating false alarms; binaries running from `/tmp`, `/var/tmp`, `/dev/shm`, or `Downloads` still trigger the temporary/Downloads question.
- Autostart uses an XDG entry in `~/.config/autostart/usual.desktop`. Data lives in `$XDG_DATA_HOME/usual` (or `~/.local/share/usual`).

## Known limits

- Connections are sampled every 5 seconds and only TCP is seen, so the app says "no connection seen", never "does not use the internet".
- "Files" counts everything a program reads and writes, which includes some that never reaches the disk.
- An app is recognised by its file name (or `.app` bundle on macOS), so two different programs with the same name share one history.
- On Windows, publisher checks run on a slow background thread during the first minutes; closing during a check can wait a few seconds while Windows finishes reading the file. History is already saved by then.
