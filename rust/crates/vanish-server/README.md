# vanish-server

The server program, `vanish`: it puts the other crates together into one running server for the
Vanish apps. The crate holds the wiring and what belongs to no other crate; the work itself is in
the crates it uses.

```
vanish serve [--base-dir PATH] [--port N | --socket PATH]
vanish --version
```

`~/.vanish` (or `VANISH_HOME`) holds everything; one server per folder. It listens on 127.0.0.1 and
the Tailscale address, port 8264, or on the socket file and nowhere else. Ctrl+C, SIGTERM, the end of
the Windows session and `POST /api/shutdown` from this PC end it.

## Modules

| Module | What it does |
| --- | --- |
| `cli`, `signals`, `session_end`, `logs` | the command line, what tells the server to stop, its log |
| `server` | one running server: what it is made of, the order it starts and stops in |
| `core`, `disk`, `replay`, `login` | puts together the core and the projects on disk; which accounts are used; the environment of the login shell |
| `environment`, `lifecycle`, `methods/config` | who this server is and what it can do, that it is ready, its config and settings |
| `methods/*`, `rpc` | the method table and what answers each method |
| `routes`, `wrong_tokens`, `preview` | the HTTP paths besides the socket: webhooks, `/mcp`, assets, uploads, the browser's streams; what a caller with a wrong token waits for |
| `host/*` | each file implements the host trait of one crate over storage |
| `host/secret_requests` | secrets a person gives an agent |
| `diffs` | what the turns of a chat changed |
| `stopping` | stops that go past a chat's own Stop button: its agent's process, one workflow of it |
| `intake` | a person's command on its way to the dispatcher, with its uploads |
| `repositories`, `background`, `awake` | which repository a project belongs to, whether anybody is looking, keeping the computer awake |
| `database` | prunes old events and gives free pages back to the disk |

## Start and stop

Start: folders, owner lock, log, database, settings, hosts, tasks and workflows, then the door.
Stop: the published address goes, the door closes, workflows close, background work, terminals, the
log, the database, the lock. Whoever started the server can wait for the lock.

`server.getQuitEffects` tells the app what would stop with the server when
its last window closes. A server started with `--service` answers that it goes on.

While nobody is connected and no chat works, only file watches and the next due task are waited for.

## Which accounts it uses

A release build uses the accounts of the settings. A development build runs only the replay agent,
a made-up one that starts no program, and refuses every other account; `VANISH_REAL_ACCOUNTS=1`
lifts that, and only the owner of the accounts decides to set it. `VANISH_REPLAY=1` does the same to
any build and wins. Tests and screenshots therefore never reach a real account.

A development build does not use Tailscale either: it listens on 127.0.0.1 only and asks nothing about
the tailnet, unless `VANISH_TAILNET=1` is set, which is for the owner of the tailnet to decide.

`VANISH_FAKE_PROGRAMS=<absolute folder>` lets a development build run fakes of the vendors' programs:
`codex`, `claude`, `agy` and `gh` directly in the folder, and `claude-worker/worker.mjs` in place of
Claude's worker. `<folder>/home` is the home folder of the server and of every account. Of its own
variables it hands on none that could name a program, a folder or a key; an account that leads
outside of the folder is refused; nothing is fetched by itself. `tests/orca.rs` shows how to use it, `tests/pull_requests.rs` with `gh`.

With the replay agent alone the server does not follow the pull requests of chats either, so it leaves
the GitHub account of its user alone.

`VANISH_REPLAY_PAUSE=<milliseconds>` caps the pauses of the replay agent. Its models are its scenes:
showcase, todo-list, approval, question, multi-turn, command-output, background, failure,
bench-heavy and bench-stream.

## The tools of agents

Agents get Vanish's own tools at `/mcp` on 127.0.0.1 with a token of their chat. Behind a socket
file there is no such address, and no other one is opened for it: agents then start
`vanish mcp-bridge`, which passes their messages on to the socket. A server of the user that does
not start in an agent is shown with its account until it starts, is changed, or the user signs in to
it (`mcp_starts.rs`).

On Linux a server that no shell started, as from the desktop or by systemd, starts itself again
with the environment of the user's login shell. `PATH` and the variables that MCP servers name are
then the same as in a terminal.

## Other computers

What servers of the same person do for each other is in `vanish-peers`, below `/api/peer/`. The app
of a computer calls `peers.offer` and `peers.passOn` on the server
there: the first lends it the app's way to an SSH server, the second hands on what that server says
needs the user, so that a phone hears it over the one connection it has.

`GET /api/ports/<port>` with `Upgrade: vanish-port` passes bytes on to a dev server of this computer.
Only ports in the list of `subscribeDiscoveredLocalServers` answer.

`VANISH_OTHER_COMPUTERS=<file>` replaces Tailscale's list of devices by
`[{"name", "host", "port", "online"?}]`; see `tests/moves.rs` and `tests/elsewhere.rs`.

## A method that is not there

It answers one error, "`name` is not available yet in this version of the Vanish server.", and a
capability is announced only when its methods work (`environment`).

| Methods | |
| --- | --- |
| `provider.chatgpt.*` | later: a second ChatGPT profile |
| `server.listTextGeneratorModels` | left out: there are no text generators that need a key |
| `server.checkSecretSource` | left out: there are no secrets from password managers |
| `tools.agentMcpServers` | left out: the files it reads can hold keys |
| `mcpApps.*`, `subscribeHtmlPreviewTheme` | left out: widgets |
| `peerLinks.*`, `threadHandoff.adopt`, `agentSessions.*` | left out: linking computers, imports other than Orca's |
| `server.updateServer*`, `server.commitDesktopUpdate`, `server.getNpmRelease` | left out: the app updates the server |
| `server.getDatabaseStorage`, `server.reclaimDatabaseSpace` | left out: the database gives its space back by itself |
| `server.getTraceDiagnostics`, `server.checkOtlpEndpoint`, `server.prepareTriage`, `provider.uploadFeedback` | left out: telemetry and triage |
| `sourceControl.star`, `sourceControl.starred`, `workflows.about` | left out: there is no sign-in to GitHub and no issue or pull request page |

Left out as a whole, and without a method: sign-in and sessions, guest links, relay, themes,
publishing a repository, managed policy, voice.
