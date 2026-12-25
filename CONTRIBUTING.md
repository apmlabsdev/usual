# Contributing

Thank you for looking. Small help counts: one description of one app is a real contribution.

## Describe an app

Use [this form](https://github.com/apmlabsdev/usual/issues/new?template=describe-an-app.yml), or open a pull request:

1. In Usual, open an app nobody described and press **Describe this app**. It copies a template with the file name, never your folders.
2. Add it as `processes/<name>.toml`. [`processes/onedrive.toml`](processes/onedrive.toml) is a good example.
3. Say what it does and when it is normal for it to use a lot. Plain words, up to 120 characters each, no opinions and no links.

A check runs on your pull request and says what is missing.

## Report a problem

Tell us what Usual said and what was true. A wrong "above usual" or a silly question is a bug too. Pictures and lists of apps can show private things: look before you post.

## Change the code

For anything larger than a small fix, open an issue first, so nobody works for nothing.

These rules keep the app what it is:

- **No networking.** `tests/offline.rs` fails if a crate, a Windows library or a call could connect.
- **No admin rights, no driver.**
- **Ask, do not judge.** The app never says "virus" or "safe". If something was not seen, it says "not seen", not "no".
- **Plain words.** Someone who never opened Task Manager must understand every sentence.
- **Light.** The part that always runs must stay small.
- All limits are in `usual::limits` in `src/usual.rs`. Change `docs/how-it-works.md` with them.
- A new feature also works from `usual-ctl`.

Use a test folder, so your own history and startup switch stay untouched. In PowerShell:

```powershell
$env:USUAL_DATA_DIR = "$PWD\target\test-data"
cargo run --example seed -- $env:USUAL_DATA_DIR demo   # invented history
cargo run -- --window                                  # the window
cargo test
```

By contributing you agree that your work is shared under the [MIT license](LICENSE).
