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

| Module | Replaces (apps/server/src) |
| --- | --- |
| `cli`, `signals`, `session_end`, `logs`, `server` | `bin.ts`, `server.ts`, `serverRuntimeStartup.ts`, `bootstrap.ts`, `serverOwnership.ts`, `serverLogger.ts` |
| `environment`, `lifecycle`, `methods/config` | `environment/ServerEnvironment.ts`, `serverLifecycleEvents.ts`, the config stream of `ws.ts` |
| `methods/*`, `rpc` | `ws.ts` |
| `routes`, `wrong_tokens` | `http.ts`, the webhook routes, assets and uploads |
| `host/*` | the layers that join services in `server.ts`; each file implements the host trait of one crate over storage |
| `host/secret_requests` | `secrets/SecretRequests.ts` |
| `diffs` | `checkpointing/CheckpointDiffQuery.ts` |
| `stopping` | `forceStopThread` and `stopWorkflow` of `ThreadManagementService.ts` |
| `intake` | `orchestration-v2/ThreadMessageIntake.ts` |
| `database` | `persistence/DatabaseStorage.ts`, pruning of old events |

## Start and stop

Start: folders, owner lock, log, database, settings, hosts, tasks and workflows, then the door.
Stop: the published address goes, the door closes, workflows close, background work, terminals, the
log, the database, the lock. Whoever started the server can wait for the lock.

`server.getQuitEffects` (not in the TypeScript server) tells the app what would stop with the server when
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
of a computer calls `peers.offer` and `peers.passOn` (not in the TypeScript server) on the server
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
| `preview.*`, `subscribePreviewEvents` | come with the browser |
| `provider.chatgpt.*` | later: a second ChatGPT profile |
| `server.listTextGeneratorModels` | dropped with the text generators that need a key |
| `server.checkSecretSource` | dropped with secrets from password managers |
| `tools.agentMcpServers` | dropped: the files it reads can hold keys |
| `mcpApps.*`, `subscribeHtmlPreviewTheme`, `device.*`, `subscribeDeviceState` | dropped: widgets and devices |
| `peerLinks.*`, `threadHandoff.adopt`, `agentSessions.*` | dropped: linking computers, old imports |
| `server.updateServer*`, `server.commitDesktopUpdate`, `server.getNpmRelease` | dropped: the app updates the server |
| `server.getTraceDiagnostics`, `server.checkOtlpEndpoint`, `server.prepareTriage`, `provider.uploadFeedback` | dropped: telemetry and triage |
| `sourceControl.star`, `sourceControl.starred`, `workflows.about` | dropped with sign-in to GitHub, issues and pull request pages |

Dropped as a whole, with their methods: sign-in and sessions, guest links, relay, themes,
publishing a repository, managed policy, voice.
