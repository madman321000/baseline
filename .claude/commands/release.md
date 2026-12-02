---
description: Cut a release (CI builds the .dmg)
argument-hint: <version> (e.g. 0.2.0)
---
Release version `$ARGUMENTS`:

1. Make sure `main` is clean and `just check` is green.
2. Bump the version to `$ARGUMENTS` in `Cargo.toml` (`[workspace.package]`), `app/tauri.conf.json` and `ui/package.json`.
3. Run `cargo check` so `Cargo.lock` picks up the new version.
4. Commit with `chore: release v$ARGUMENTS`, tag it `v$ARGUMENTS` and push both: `git push origin main --tags`.
5. `.github/workflows/release.yml` builds the unsigned `.dmg` and `.app.zip` and attaches them to a GitHub Release.
   Watch it with `gh run watch`.
6. Summarise the changes since the previous tag in the release notes (`gh release edit`).
