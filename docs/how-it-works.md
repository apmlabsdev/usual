# How it works

```mermaid
flowchart LR
  W[Windows: processes, services,<br>graphics counters, connection table] -->|every 5 s| R[Recorder<br>usual.exe --background]
  R -->|one average per minute| F[(Files in the data folder)]
  F --> V[Window<br>usual.exe --window]
  F --> C[usual-ctl.exe]
  V -->|It's fine, delete, stop| F
```

The recorder is the only one that writes history. The window is a separate process, so the part that always runs stays small.

| Part | File |
|---|---|
| Facts from Windows | `src/win/` |
| Which processes are one app | `src/apps.rs` |
| What is remembered | `src/history.rs` |
| What is usual, and all limits | `src/usual.rs` |
| "Worth a look" | `src/advice.rs` |
| Sentences and numbers | `src/report.rs` |
| Recorder, icon, window, command tool | `src/recorder.rs`, `src/tray.rs`, `src/gui.rs`, `src/bin/usual-ctl.rs` |

## Rules

- **Usual** is the middle value of the last 14 days, without today, counted only while the app ran. It needs 3 such days.
- **Above usual** means over twice the level the app stays under 90% of the time, for 5 minutes in a row, and over 5% CPU, 500 MB, 20 MB/s of files, 15% graphics or 500 MB of video memory.
- **Gets less than usual** appears only while the processor is over 85% full and the app gets under 75% of what it usually gets while working. It says what is seen, not why.
- **Worth a look** shows at most 3 questions. "It's fine" silences that question for that app, or for that exact file when the file is the question. When the file is replaced, it asks again.

## Known limits

- The file behind a process comes from `NtQuerySystemInformation`, class 88, which Microsoft does not document. Without it the app falls back to a documented call that sees fewer processes.
- A publisher is checked only with what is already on the PC. If Windows would need to download a certificate, the answer is "can't check".
- Store apps are signed as a package. The app trusts files in the protected `WindowsApps` folder when their package has a signature; it does not check the signature again.
- Video memory is what the app keeps on the graphics card. On PCs whose graphics have no memory of their own (or under 1 GB), it is the part of normal memory they borrow. Apps on the built-in graphics of a PC that also has a card show none. History from before video memory was measured is kept; its comparison starts after three days.
- Connections are sampled every 5 seconds and only TCP is seen, so the app says "no connection seen", never "does not use the internet".
- "Files" counts everything a program reads and writes, which includes some that never reaches the disk.
- An app is recognised by its file name, so two different programs with the same file name share one history.
- In its first minutes the app checks the publisher of every running program. If it is closed during that, the process can stay for some seconds until Windows finishes reading the file. History is already saved by then.
