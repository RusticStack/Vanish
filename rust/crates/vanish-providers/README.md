# vanish-providers

The provider accounts of Vanish: which there are, how they are doing, how to sign in, which models,
skills and commands they offer, how their programs are installed and updated, and the adapters that
run chats on them. The accounts are Claude Code, Codex, Antigravity, Devin, Grok Build and "Replay (dev)".

Everything is asked of the user's own `claude`, `codex`, `agy`, `devin` and `grok` through
`vanish-claude`, `vanish-codex` and `vanish-acp`. This crate opens no login file, copies no token
and makes no network request.

## Use

```rust,ignore
let providers = Providers::new(options, &settings);          // shows the last check, starts nothing
let chats = providers.serve_chats(&sessions, env, host);     // adapters, now and after changes
let follow = providers.follow(&settings);                    // accounts as the settings change
providers.check_new();                                       // one check per account
```

`vanish-server/src/methods/providers.rs` does this and answers the methods.

- `registry`: the accounts and their snapshots (`subscribe`). A check runs at the start, when an
  account changes, after a sign-in, installation or update, and when a client asks. There is no
  timer in here: the server's clock calls `check_on_time` while somebody uses Vanish.
- `cli` opens an empty ACP session to discover the options of an enabled Devin or Grok
  Build profile. It sends no prompt or MCP servers. The CLI reports choices for the active model
  and can update them in a chat. Chat choices stay local to the chat. Each new driver is off
  until the owner enables it and uses the vendor's terminal for sign-in and updates.
- `view`: what clients are sent (`statuses`, `refresh_request`).
- `auth`: sign-in and sign-out, one at a time per sign-in folder. Closes the chats that use it.
- `install`, `maintenance`: the vendors' own installers and update commands, only when asked.
- `autoupdate`: runs those update commands without being asked, for who switched that on.
- `adapters`: an adapter belongs to an id of the settings and looks up its account for each chat.
- `models`: the list shipped with Vanish (`model-manifest.json`); it adds to what the programs list.
- `skills`: skills and slash commands per folder, read once and on demand.
- `antigravity::customizations`: has an account with its own folder load the user's rules and
  skills for all projects, through files that name them.
- `facts`: what the queue of delegated turns must know (sign-in folder, first check, usage).
- `confine`: with `Options::only_in` only accounts whose program and folders lie in one folder
  can be used, for development builds with fake programs. With `Options::replay` only the replay
  account can.

An account with a folder of its own (`homePath`) that is not there starts no program, which would
make an empty one. It is shown as signed out with the folder's path; signing in makes the folder.

## Tests

`cargo test -p vanish-providers` needs `node` on `PATH`. The programs are fakes in `tests/fake`, with
temporary homes. `tests/fixtures` holds recorded answers for the same fakes; snapshots, models and
skills are compared field by field.

## Left out, to keep vendor accounts safe

- Claude: reset credits and the organization id (both read the login file), usage read with a copied
  token, the account in `.claude.json`, the SDK's private `getSettings`. Claude in Chrome is not
  switched on by itself: whether the user turned it off stands only in `.claude.json`, beside the
  account. `--chrome` in the launch arguments does it.
- Antigravity: the sign-in helper that reads its token file, its usage (`agy usage` needs that file,
  `agy acp` reports none) and the account's address.
- Codex: "Sign in with ChatGPT" for apps and its shared token broker, OpenAI's models endpoint, the
  originator override.
- Version lookups of our own (`npm` is asked), private copies of the programs.

## Decisions

- The newest version is asked through `npm`, also for a program its own installer put there: at most
  every six hours, and only while automatic updates are on or somebody asks for the accounts. Without
  `npm`, and for Antigravity, no update is announced. "Update" is offered for all.
- Claude always signs in with the code its page shows.
- The Codex process of a check stays 30 seconds for the next question, then ends.
- Antigravity needs 1.5.30 (one sign-in per folder). A check runs only `agy --version`; whether it is
  signed in shows after a sign-in, a model refresh or a chat.
- Effort caps and addresses of Claude come from its settings files, not from Windows policies.
- `/feedback` of Codex, which sends the chat and logs to OpenAI, is not offered.
- A program installed while the server runs is looked for when an app comes to the front, on "Check
  accounts" and when a chat cannot start (`Providers::look_again`), by no clock.
- `VANISH_CLAUDE_PROBE_TIMEOUT_MS`, `VANISH_CODEX_…` and `VANISH_ANTIGRAVITY_…` give checks more time
  on a slow computer.
