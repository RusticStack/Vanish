# Vanish

Vanish is an app for working with coding agents (Claude Code, Codex and Antigravity), for Windows, Linux and Android. A Rust server runs the agents and keeps projects, chats and schedules; the app connects to one or several servers and shows them. It is written for one person and their own computers.

It began as a port of T3 Code. Nothing of that program is left in the repository except its license, notes of origin and recordings of its behaviour that tests compare with.

## What has to stay true

- **Light and quick.** That is why it was rewritten. Nothing repaints, polls or wakes up while nothing changes, on the phone above all. Lists are virtual, and typing, scrolling and switching chats never wait for the server or the disk. Measure before and after when you touch a hot path.
- **The vendors' accounts are safe.** Only the vendor's own, unmodified program signs in, keeps tokens and talks to the vendor. Our code never opens, copies or sends a login file, never calls a vendor with the user's credentials, never changes accounts by itself, and never gives itself another client's name.
- **No sign-in of our own.** The server listens on 127.0.0.1 and on this computer's Tailscale address, on an SSH server on a private socket file only. A device is let in when Tailscale says that it belongs to the same user. Web pages are kept out by the `x-vanish-app` header, Host and Origin. Read `rust/crates/vanish-http/README.md` before you touch this.
- **GitHub only through the user's `gh`.** Vanish never asks for a token. Pull requests and issues are the agents' work; Vanish only watches the pull request of a chat.
- **Orca is only read,** never written, also while it runs.
- **No telemetry, English only, dark only.**
- **Nothing the user wrote is lost.** The connection may break at any moment, and the server may be killed at any moment.

## Where things are

| Folder | What |
| --- | --- |
| `app/` | The app: TSX on Native Shell (NSH). Start with `app/README.md` |
| `app/src/ui` | The controls. Read its README before you build a screen, and `app/DESIGN.md` for colors, sizes and motion |
| `app/src/shell` | Window, navigation, shortcuts, settings of the device, the phone's frame |
| `app/src/features/<name>` | One folder for each screen; a feature never imports another one |
| `app/ext/vanish-native` | What TSX gets from Rust. A Cargo workspace of its own |
| `rust/crates/vanish-client` | Connections and live state of the app, without any UI |
| `rust/crates/vanish-server` | The program `vanish`: puts the other crates together |
| `rust/crates/vanish-core` | Commands, events, stored state, effects, provider sessions. Its README first |
| `rust/crates/vanish-contracts`, `vanish-rpc` | What goes over the wire, and how |
| `rust/crates/vanish-{claude,codex,acp}` | The vendors' programs. `vanish-claude/worker` is the only Node code that ships |
| `skills/vanish-workflows` | The format of workflow files, for agents. `vanish-mcp` hands it out |
| `docs/user` | For users. Every sentence is true for the app as it is |

Every crate has a README or says at the top of `src/lib.rs` what it does. Logic that is not drawing belongs in Rust, where it is tested without a screen: what an area shows in `vanish-client`, what the server decides in the server's crates. TSX never reads the server's JSON and keeps no copy of its state.

## Build and test

Once after cloning, run `npm ci` in `rust/crates/vanish-claude/worker`: Claude Code and the tests of `vanish-claude` need it. Run cargo inside the repository: `.cargo/config.toml` links the C runtime statically, and without it the programs need the Visual C++ redistributable.

```sh
cd rust
cargo check -p vanish-git --tests    # while you work
cargo test -p vanish-git             # one crate at a time; the whole workspace takes very long
cargo clippy -p vanish-git --all-targets
cargo fmt -p vanish-git              # without -p it formats everybody's files
```

```sh
cd app                               # nsh 0.11.0
nsh check                            # types
node scripts/screens-test.mjs files.test.tsx   # screens with invented data, without cargo; no name runs all of them
```

- Tests of the app with the real server: `app/scripts/server-test.sh` and `app/scripts/*-live.mjs`; each says at its top what it needs.
- Pictures: `app.screenshot(path)` in a test that runs with `--target windows --headless`, with `VANISH_LOG_DIR` set to an empty folder. Look at every picture of a screen you changed.
- A new or changed dependency: write the notices again (`app/scripts/licenses.mjs`).
- Tests marked `#[ignore]` say what they need. Run a measurement in release.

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
- `spawn` panics in functions and classes that TSX calls, and only in the running app. Use `live::keep_running`. Tell TSX things only through `live::tell`, which keeps their order.
- `measure_text` in Rust rounds up to whole points. Measure a long repetition and divide.
- What must survive a closed panel lives in a signal at module level, keyed by chat.

**Rust**

- `vanish-contracts` derives `Read`, not `Deserialize`: serde's own derive took 4 GB to compile.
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
