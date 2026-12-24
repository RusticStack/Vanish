# Vanish desktop

The Vanish app for Windows and Linux, built with NSH 0.11.0 (only by path: `C:/dev-overflow/nsh-0.11.0/x/nsh/bin/nsh.exe`, below `nsh`).

`src/ui` holds the controls (`src/ui/README.md`), `src/shell` the window, navigation and shortcuts, `src/features/<name>` the screens, `src/fixtures` invented data, `ext/vanish-native` the Rust binding. The design is in `DESIGN.md`.

## Before building

On the shared development PC, start every heavy command (`cargo` and `nsh` build, check, test, run) through the limiter, one command per call: `bash C:/dev-overflow/vanish-target/slot.sh nsh check`.

Set a target folder outside the repository and limit the jobs:

```sh
export CARGO_TARGET_DIR=C:/dev-overflow/vanish-target/app CARGO_BUILD_JOBS=6
```

If `C:/Projects/Vanish-nsh-trial/MEASURING` exists, wait until it is gone. The first build of the binding takes several minutes.

## Run

```sh
nsh run --target windows    # or: nsh dev, to reload as files change
```

## Test

```sh
nsh check                   # types
nsh test                    # headless tests (*.test.tsx)
cd ext/vanish-native && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## Package

```sh
node scripts/version.mjs 1.2.0         # the one version of app, server and packages
node scripts/package.mjs windows      # an installer and a zip; or linux (on Linux), or android
node scripts/release.mjs              # all of them, with notes and checksums; publishes nothing
```

Each script says at its top what it needs. The server, the servers for Linux computers and Claude's worker lie in `server/` beside the app. Try packages with `--trial`: that app has an id of its own and leaves an installed Vanish alone. On Linux, `./install.sh` in the unpacked folder puts it into the start menu.

The app updates itself from the releases of this repository, through `gh` on the computer whose server it asks (`src/shell/updates.ts`, `vanish-server/src/updates.rs`). Keep the names of the files and `latest.json`: installed apps look for them.

Packaged builds run as a single instance and claim `vanish://` links: the first start of a packaged exe writes that claim to the user's registry, pointing at that exe.

## Icons

`node scripts/icon.mjs <lucide name>` adds a glyph; with no name it also remakes `assets/icon.svg` from the logo in `src/shell/brand/mark.ts`.

## Logs

Starts, normal ends and Rust panics go to `%LOCALAPPDATA%/dev.rusticstack.vanish/logs/vanish.log` (Linux: `~/.local/state/dev.rusticstack.vanish`), two files of at most 256 KiB, on this computer only. `VANISH_LOG_DIR` moves them.
