<div align="center">

<img src="docs/img/icon.png" width="88" alt="">

# Usual

**What is different about your PC today?**

A small Windows app that learns what each program normally uses on *your* PC<br>
and tells you, in plain words, when something uses more.

[![check](https://github.com/apmlabsdev/usual/actions/workflows/check.yml/badge.svg)](https://github.com/apmlabsdev/usual/actions/workflows/check.yml)
[![release](https://img.shields.io/github/v/release/apmlabsdev/usual?label=release)](https://github.com/apmlabsdev/usual/releases/latest)
[![license: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

[**Download for Windows**](https://github.com/apmlabsdev/usual/releases/latest) · [How it works](docs/how-it-works.md) · [Describe an app](#describe-an-app-no-code-needed)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/window-dark.png">
  <img src="docs/img/window-light.png" width="620" alt="The Usual window. Google Chrome uses 9.0 GB of memory, usually 2.9 GB. OneDrive uses 22% of the processor, usually 1%.">
</picture>

<sub>Pictures use invented numbers.</sub>

</div>

## Why

Your render took 30 minutes last week and takes 55 today. Task Manager shows what is big. It does not show what is *different*.

Usual does. It sits next to the clock and compares each app only with itself, on your PC:

> **OneDrive:** 22% CPU, usually 1%<br>
> **Premiere Pro:** 55% CPU, usually 84% when busy

It also asks about things that look odd or forgotten: *"Node.js has been running for 3 days and uses 1.2 GB. Still need it?"* Say "It's fine" and it stops asking.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/img/processor-dark.png">
  <img src="docs/img/processor-light.png" width="560" alt="The same window showing only processor use, the busiest app first.">
</picture>

<sub>Look at the processor, memory or video memory alone, now or over the last day.</sub>
</div>

## Install

1. Download `usual-windows-x64.zip` from the [latest release](https://github.com/apmlabsdev/usual/releases/latest) and unzip it somewhere it can stay.
2. Start `usual.exe`. No installer, no admin rights, no account.
3. Give it time. **The comparison starts after 3 earlier days with data.** Until then you see what each app uses.

The app is not signed yet, so Windows may warn you: choose **More info**, then **Run anyway**. The zip is built by GitHub from this code, and you can check that:

```
gh attestation verify usual-windows-x64.zip --repo apmlabsdev/usual
```

To remove it, turn off **Start with Windows** and press **Delete history** in Settings, quit it from its icon next to the clock, then delete the folder.

This is an early version, so far tried on one Windows 11 PC. It is made for Windows 10 and 11. [Tell us](https://github.com/apmlabsdev/usual/issues/new/choose) how it goes on yours.

## It never connects to the internet

- There is no networking code in the program, and [a test](tests/offline.rs) fails if some appears.
- It reads the list of connections Windows already keeps, to say which apps are connected. It opens none itself and saves no addresses.
- What it learns stays in `%LOCALAPPDATA%\APM Labs\Usual`. No window titles, no commands. One button deletes it all.
- It cannot update itself. The links in Settings open in your browser, only when you click them.

<details>
<summary>Exactly what it keeps, and for how long</summary>

| What | How long |
|---|---|
| Use by the minute, per app | up to 2 days |
| A summary per day, per app | 14 days |
| Names of apps | 90 days after they last ran |
| File locations and whether the file has a publisher | as long as the program is installed |
| Your "It's fine" answers | until you delete them |

</details>

## What it does not do

- It is not an antivirus. It asks questions, it does not give verdicts.
- It does not close, clean or "optimize" anything.
- It cannot see heat, or that today's project is simply heavier. When it finds nothing, it says so.
- It learns only while it runs.

## Describe an app, no code needed

Most people do not know what `RuntimeBroker.exe` is. Each file in [`processes/`](processes) explains one app in plain words:

```toml
match = ["OneDrive.exe"]
name = "OneDrive"
maker = "Microsoft"
what = "Keeps your files in step with Microsoft's cloud."
busy = "While many or large files sync."
```

Is one missing? [Fill in this form](https://github.com/apmlabsdev/usual/issues/new?template=describe-an-app.yml), or add the file yourself in a pull request. It ships with the next version, for everyone.

## Build it yourself

You need [Rust](https://rustup.rs/) on Windows.

```
git clone https://github.com/apmlabsdev/usual
cd usual
cargo build --release
cargo test
```

`usual.exe` is the app. `usual-ctl.exe` does the same from a terminal: try `usual-ctl help`. Start with [CONTRIBUTING.md](CONTRIBUTING.md) and [how it works](docs/how-it-works.md).

---

Made by [APM Labs](https://apmlabs.dev/). [MIT license](LICENSE).
