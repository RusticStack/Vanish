# Vanish

Vanish is an app for working with coding agents (Claude Code, Codex and Antigravity) on Windows, Linux and Android. It is written for one person and their own computers.

It began as a port of T3 Code. Nothing of that program is left in the repository except its license, notes of origin and recordings of its behaviour that tests compare with.

## What has to stay true

- **Light and quick.** That is why it was rewritten. Nothing repaints, polls or wakes up while nothing changes, on the phone above all. Lists are virtual, and typing, scrolling and switching chats never wait for the server or the disk. Measure before and after when you touch a hot path.
- **The vendors' accounts are safe.** Only the vendor's own, unmodified program signs in, keeps tokens and talks to the vendor. Our code never opens, copies or sends a login file, never calls a vendor with the user's credentials, never changes accounts by itself, and never gives itself another client's name.
- **No sign-in of our own.** The server listens on 127.0.0.1 and on this computer's Tailscale address, on an SSH server on a private socket file only. A device is let in when Tailscale says that it belongs to the same user. Web pages are kept out by the `x-vanish-app` header, Host and Origin. Read `rust/crates/vanish-http/README.md` before you touch this.
- **GitHub only through the user's `gh`,** except for Vanish's own updates, which come from its public releases without any account. **Gitea only through the user's `gt`**, for an exact signed-in instance including scheme, port and base path. A message or a remote URL alone never authorizes a Gitea API request. Vanish never asks for or keeps a token.
- Pull requests and issues are the agents' work. Use the primary for pushes and pull requests. Check `git config --local --get vanish.primaryRemote` before relying on the upstream. Leave the mirror to sync. Vanish links and watches the pull request of a chat.
- **Orca is only read,** never written, also while it runs.
- **No telemetry, English only, dark only.**
- **Nothing the user wrote is lost.** The connection may break at any moment, and the server may be killed at any moment.

## Where code belongs

- Logic that is not drawing belongs in Rust, where it is tested without a screen: what an area shows in `vanish-client`, what the server decides in the server's crates. TSX never reads the server's JSON and keeps no copy of its state.
- New code in `app/src/features/<name>` imports from `src/ui` and `src/shell/api`, not from another feature.
- Before you build a screen, read `app/src/ui/README.md` for the controls and `app/DESIGN.md` for colors, sizes and motion.
- `skills/vanish-workflows/SKILL.md` and `skills/vanish-review/SKILL.md` are compiled into the server, which hands them to agents.

## Build and test

Once after cloning, run `npm ci` in `rust/crates/vanish-claude/worker` for Claude Code and the tests of `vanish-claude`. Run cargo inside the repository so `.cargo/config.toml` links the C runtime statically on Windows. Otherwise the programs need the Visual C++ redistributable.

Rustup installs the nightly pinned in `rust-toolchain.toml`. Move to another day only on purpose and after all tests. Use no `#![feature(...)]`. To return to stable 1.101 or newer, remove the pin and both occurrences of `-Zunstable-options` and `--jobs-frontend=8` in `.cargo/config.toml`. Keep `+crt-static` on Windows.

```sh
cd rust
cargo check -p vanish-git --tests    # while you work
cargo nextest run -p vanish-git --test status   # only the tests your change touches, never a whole suite
cargo clippy -p vanish-git --all-targets
cargo fmt -p vanish-git              # without -p it formats everybody's files
```

Whole suites, clippy for both systems, packages and APKs are the work of GitHub Actions, not of this computer. A push to `main` and a pull request start the tests of what changed and of what uses it (`.github/workflows/test.yml`); `gh run view --log-failed` shows what failed. `.github/affected.mjs` decides that from the `Cargo.toml` files: name a file there that a crate reads from outside its folder. A test that a runner cannot pass is left out in the profile `ci` of `rust/.config/nextest.toml`, with the reason, and keeps running here. A release is started by hand and made there too (`app/README.md`, Package).

The commands of the app are in `app/README.md`. `app/ext/vanish-native` is a Cargo workspace of its own.

- Tests of the app with the real server: `app/scripts/server-test.sh` and `app/scripts/*-live.mjs`; each says at its top what it needs.
- Pictures: `app.screenshot(path)` in a test that runs with `--target windows --headless`, with `VANISH_LOG_DIR` set to an empty folder. Look at every picture of a screen you changed.
- A new or changed dependency: write the notices again (`app/scripts/licenses.mjs`).

### Recordings

Files in `tests/fixtures` and `tests/recorded` hold what the original did with the same input. When a test differs from one, the code is wrong until somebody decides otherwise; then the difference is named in the test, with its reason. Only those of `vanish-git` can be made again (`VANISH_RENEW=1 cargo test -p vanish-git`); read the difference in the recordings before you keep it.

## Running it safely

- A development build of the server runs only the replay agent, which starts no program, and does not use Tailscale. `VANISH_REAL_ACCOUNTS=1` and `VANISH_TAILNET=1` lift that. **Only the owner of the accounts decides to set them,** never an agent, never a test.
- Set `VANISH_REPLAY=1` as well when the program might be a release build, and always give a server its own empty `--base-dir`. `~/.vanish` is in use while you work: never start a second server on it, never open its database for writing, never clean it up.
- `VANISH_FAKE_PROGRAMS=<folder>` runs invented programs in place of the vendors' (`app/scripts/invented-programs.mjs`).
- End only processes whose id you kept when you started them, or a server with `POST /api/shutdown` and the header `x-vanish-app`. Never end by name or pattern: you are probably running inside Vanish.
- Do not start Windows programs of ours from Git Bash when they must not find what is installed: it gives them the real `ProgramFiles` whatever the script sets. `app/scripts/without-programs.mjs` does it.

## Traps

**App**

- `app/NSH-ISSUES.md` lists the faults of NSH that were met, with the way around each. Add to it.
- `x() ? <A /> : null` builds the branch anew whenever anything that `x()` reads changes: focus and scrolling are lost. Use `<If when={...}>`.
- `spawn` panics in functions and classes that TSX calls, and only in the running app. Use `live::keep_running`.
- What must survive a closed panel lives in a signal at module level, keyed by chat.

**Rust**

- A new method needs its type in the contracts, its handler, a capability if clients must know, and a client that sends it.
- What happens later is found again from stored rows, not only from a timer: timers stand still while the computer sleeps, and a restart forgets them.
- The database has numbered versions. A change of the schema is a new step, never an edit of an old one.
- Text can hold lone surrogates, paths can hold anything: read JSON from outside with `vanish_contracts::json`.

**Windows and Linux**

- Every program we start goes through `vanish-terminal` or the vendor's crate, so that its children end with it and no console window opens. We never read another program's environment.
- An npm launcher script is not a program the server can start; it looks for the program behind it.
- systemd ends `user@UID.service`, and every scope in it, after the last login unless the user lingers. Agents of a server started over SSH therefore run in a process group.
- Paths go out as the system writes them. Tests must pass in a folder with spaces and on both systems.

## Changes

- Small models over machinery: understand the real constraint, then write the least that makes the right behaviour unsurprising. Do not keep complexity because it is there.
- A feature is done when it works everywhere it belongs: desktop and phone, menu, command palette and shortcut, this computer and another one, and with a way back for each way in.
- A test stays when it guards something a user relies on. No sleeping and no polling in tests.
- Comments only for what the code cannot show: a constraint, a quirk of somebody else's program. Docs are changed together with what they describe. No plans, notes or reports in the repository.
- Commit messages: `feat(git): what changed, in plain words`. Commit and push only when asked to.
