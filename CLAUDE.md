# Usual

Free Windows, macOS, and Linux app: which apps use more than they usually do on this computer, plus friendly questions about odd ones. How it works: `docs/how-it-works.md`.

- Never add networking code or crates: `tests/offline.rs` guards it across Windows, macOS, and Linux. No admin rights, no driver.
- Never write "virus", "safe" or "hacker" in the app. Ask, do not judge. When something was not seen, say "not seen", not "no".
- Platform backends live in `src/os/` (with Windows code in `src/win/`). Keep core modules platform-agnostic.
- All limits are in `usual::limits`. Change them there and in `docs/how-it-works.md`.
- `processes/*.toml` are the descriptions the community edits; the test in `src/catalog.rs` is the check they see, so keep its messages clear.
- Set `USUAL_DATA_DIR` to a test folder for every run that is not the person's own.
- Releases: raise `version` in `Cargo.toml`, push a tag `v<version>`; `.github/workflows/release.yml` builds Windows, macOS (arm64 + x64), and Linux (x64) and makes a draft. Ask the maintainer before tagging or publishing.
- README pictures: `examples/shot.rs`, with invented history from `examples/seed.rs`.

## Personal conventions

The maintainer's own working rules are in `CLAUDE.local.md`, which is not in the repository.
