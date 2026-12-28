# The Vanish app

For Windows, Linux and Android, built with NSH 0.11.1 (`nsh` below; NSH changes a lot before 1.0, so use this version).

`src/ui` holds the controls (`src/ui/README.md`), `src/shell` the window, navigation and shortcuts, `src/features/<name>` the screens, `src/fixtures` invented data, `ext/vanish-native` the Rust binding. The design is in `DESIGN.md`.

## Moving a thread to another computer

On desktop or phone, open the thread menu while the agent is working. Choose **Move after this turn** to let it finish, or **Stop, then move** to ask it to stop. Choose a machine, project and account. Stopping needs a separate confirmation. Both commands are in the command palette and can be assigned shortcuts in Settings. On an older server, wait for the turn to finish and use **Continue on another machine**.

The thread shows the destination. Use **Cancel move** there to keep working on this computer. Cancelling a move won’t restart a stopped turn. A new message, queued instruction, unanswered question or unfinished background task can prevent departure. Check the message in the thread before trying again.

After arrival the original stays readable. To move back, start another move from the new owner. It needs a route to the original computer. An SSH connection in the other direction alone won’t provide one.

## Before building

Run builds inside the checkout so rustup uses the nightly pinned in `rust-toolchain.toml` for both NSH and `ext/vanish-native`. The repository's `.cargo/config.toml` sets the number of compiler frontend threads and links the Windows C runtime statically.

Set a target folder outside the repository; the build of the binding is large and its first run takes a long time:

```sh
export CARGO_TARGET_DIR=<folder> CARGO_BUILD_JOBS=6
```

`nsh` writes into `app/.nsh`, so two runs in one checkout disturb each other.

## Run

```sh
nsh run --target windows    # or: nsh dev, to reload as files change
```

## Test

```sh
nsh check                                   # types
node scripts/screens-test.mjs               # every screen with invented data and without cargo, or only the files you name
node scripts/screens-test.mjs --native      # Windows, real binding and invented chats, with the window hidden
VANISH_FIXTURES=1 nsh test App.test.tsx     # one file with the real vanish-native, and scripts/*-live.mjs with a real server
cd ext/vanish-native && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

GitHub runs the tests of a push to `main` and of a pull request, on Windows and Linux (`.github/workflows/test.yml`): only what changed and what uses it, counted from the last push that was green. `gh workflow run Test` tests everything, `gh run watch` follows it and `gh run view --log-failed` shows what went wrong. The tests that need a real server (`scripts/*-live.mjs` and the like) do not run there.

Changes to the binding, its Rust dependencies, its callers or the tests of that boundary also run `--native`. It checks the generated declarations against the stand-in in `scripts/mirror/bindings.ts`, starts with a fresh home and tests recovery after an interrupted run, a long chat, attachment chips and a search reply that arrives after changing chats. It also exercises the long composer, folded diffs, background rules and move review. It prints timings and saves pictures in `.nsh/test`. GitHub keeps those pictures for one day in `native-screens`.

Run the **Startup** workflow by hand to measure a Windows release copy on a hosted machine with an invented local server. It takes five samples each with an empty cache, a warm cache, a disconnected server and an interrupted previous run. For each launch it records the first picture, a visible thread title, a one-letter edit in the composer and, when connected, a fresh title. These are frame estimates. The `startup` artifact also includes 30-second samples at idle and with three streams. See `scripts/measure/run.ps1` for the same measurements on a dedicated machine.

## Package

```sh
node scripts/version.mjs 1.2.0         # the one version of app, server and packages
node scripts/package.mjs windows      # an installer and a zip; or linux (on Linux), or android
node scripts/release.mjs              # all of them, with notes and checksums; publishes nothing
```

Each script says at its top what it needs. The server, the servers for Linux computers and Claude's worker lie in `server/` beside the app. Try packages with `--trial`: that app has an id of its own and leaves an installed Vanish alone. On Linux, `./install.sh` in the unpacked folder puts it into the start menu.

A release is made on GitHub: `gh workflow run Release` tests everything, makes the packages of all systems, signs them and leaves a draft of the release that only the owner sees (`.github/workflows/release.yml`). Read its notes, try its packages, then publish it on the page of the releases. `gh workflow run Release -f trial=true` tries all that with made-up keys: no draft, and the packages stay with the run for a day. The real keys are secrets of the environment `release` (Settings > Environments), which only `main` may use:

```sh
gh secret set VANISH_UPDATE_KEY --env release < vanish-update.secret      # what nsh keygen wrote
base64 -w 0 <keystore> | gh secret set ANDROID_KEYSTORE --env release     # with the key "vanish"
gh secret set NSH_KEYSTORE_PASSWORD --env release                         # asks for it
```

`setup/windows.ps1` and `setup/linux.sh` prepare a whole computer from the newest release. They find it by the names in its `SHA256SUMS`. `node --test setup/test.mjs` tries both with invented programs.

The app updates itself from the public releases of this repository, which the server of a connected computer downloads for it (`src/shell/updates.ts`, `vanish-server/src/updates.rs`). Keep the names of the files and `latest.json`: installed apps look for them. `release.mjs` signs `latest.json` with the key whose public half is `updater.publicKey` in `nsh.json`, and apps take nothing else: whoever loses the secret half has to install the next version by hand everywhere. A server that runs as a service replaces itself when somebody presses **Update** on another computer (`vanish-server/src/self_update.rs`). It expects itself in the folder where `package.mjs` and the setup put it, and the new version has to pass `vanish try-out` first.

Packaged builds run as a single instance and claim `vanish://` links: the first start of a packaged exe writes that claim to the user's registry, pointing at that exe.

## Icons

`node scripts/icon.mjs <lucide name>` adds a glyph; with no name it also remakes `assets/icon.svg` from the logo in `src/shell/brand/mark.ts`.

## Logs

Starts, normal ends and Rust panics go to `%LOCALAPPDATA%/dev.rusticstack.vanish/logs/vanish.log` (Linux: `~/.local/state/dev.rusticstack.vanish`), two files of at most 256 KiB, on this computer only. `VANISH_LOG_DIR` moves them.
