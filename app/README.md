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
nsh build --release
nsh package --target windows    # or linux, on Linux
```

Packaged builds run as a single instance and claim `vanish://` links: the first start of a packaged exe writes that claim to the user's registry, pointing at that exe.

## Icons

`node scripts/icon.mjs <lucide name>` adds a glyph; with no name it also remakes `assets/icon.svg` from the logo in `src/shell/brand/mark.ts`.

## Logs

Starts, normal ends and Rust panics go to `%LOCALAPPDATA%/dev.rusticstack.vanish/logs/vanish.log` (Linux: `~/.local/state/dev.rusticstack.vanish`), two files of at most 256 KiB, on this computer only. `VANISH_LOG_DIR` moves them.
