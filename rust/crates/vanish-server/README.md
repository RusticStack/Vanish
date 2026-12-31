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

## Start and stop

Start: folders, owner lock, log, database, settings, hosts, tasks and workflows, then the door.
Stop: the published address goes, the door closes, workflows close, background work, terminals, the
log, the database, the lock. Whoever started the server can wait for the lock.

`server.getQuitEffects` tells the app what would stop with the server when
its last window closes. A server started with `--service` answers that it goes on.

Before a deferred stop or update, and when deciding whether to keep the computer awake, the
server checks live runs and outstanding provider tasks. An awaited command can outlive its turn.
Waiting for an answer from a person alone permits sleep. A failed read is retried before stopping.

A config subscription sends the server identity and settings first. Clients share the checks
for installed editors, scratch folders and SSH reachability. A second snapshot supplies anything
that was still missing. Scratch chats stay unavailable until Git has answered.

## Work while idle

The app and the server use the same Rust rules for **Settings → Maintenance → Background activity**.

| Profile | Git fetch | Account checks |
|---|---:|---:|
| Performance | 15 s | 1 min |
| Balanced | 30 s | 5 min |
| Battery saver | Off | 15 min |

Custom rules inherit the chosen profile. Zero disables timed checks of that kind. A zero Git
interval also skips the initial project lookup and automatic pulls, even for projects that opt in.
Opening a Git status still reads the checkout and its known upstream. Once that read succeeds,
disabled fetches have no timer. Changing the interval reschedules open checkouts. A quiet
checkout waits up to five minutes between fetches, or longer if the chosen interval is longer.
Manual actions and initial account discovery still work.

The clock waits for the next due job. Account checks need a current client activity report.
Balanced and Battery saver also require focus or recent interaction. Optional deadlines within
one second of each other share the later wake and power check. When nobody is there, enabled
automatic pulls can still run at startup, then at most once per half hour per checkout. Enabled
provider updates can run after five minutes, then every two hours while unattended.

Without a client the server still watches files, runs due tasks and handles alerts. Cleanup runs
at startup, hourly, when its rules change or when requested. Database maintenance starts after
ten minutes and recurs every six hours.

A visible app asks for pressure warnings. The first listener checks for existing shortages.
While a gauge is visible, an agent or pull request check works, or **Protect this PC** is on,
listeners share a five-second sampler. Otherwise an OS pressure signal can wake a check, and
an outstanding severe warning is rechecked after 20 seconds. Only changes go over the wire.
An explicit placement request takes a recent or fresh reading without starting a sampler.
Older clients without on-demand pressure support keep continuous readings while connected
to the config stream.

## Protect this PC

This server setting is off by default. Turn it on in **Settings → Maintenance** for the computer
that needs room. During sustained CPU, memory, I/O or disk space pressure, the server spaces new
agent delegations ten seconds apart, admits one background checkout or move pack at a time,
keeps the initial thread title and defers automatic pulls and provider updates. The clock
rechecks deferred maintenance five minutes later. An open Git status can still show incoming
commits and tries again at its next fetch. Manual pulls, account checks, scheduled tasks,
user turns, manual title changes, approvals and cancellations remain available.

Running work stays where it is. To offload a thread, choose **Continue on another machine…**
in its menu. Turning the setting off releases waiting work. The setting does not change sign-in,
process priorities, Linux service installation or what happens at SSH logout.

## Which accounts it uses

A release build uses the accounts of the settings. A development build runs only the replay agent,
a made-up one that starts no program, and refuses every other account; `VANISH_REAL_ACCOUNTS=1`
lifts that, and only the owner of the accounts decides to set it. `VANISH_REPLAY=1` does the same to
any build and wins. Tests and screenshots therefore never reach a real account.

A development build does not use Tailscale either, nor does any build with `VANISH_REPLAY=1`: it
listens on 127.0.0.1 only and asks nothing about the tailnet, unless `VANISH_TAILNET=1` is set, which
is for the owner of the tailnet to decide.

`VANISH_FAKE_PROGRAMS=<absolute folder>` lets a development build run fakes of the vendors' programs:
`codex`, `claude`, `agy`, `gh` and `gt` directly in the folder, and `claude-worker/worker.mjs` in place of
Claude's worker. `<folder>/home` is the home folder of the server and of every account. Of its own
variables it hands on none that could name a program, a folder or a key; an account that leads
outside of the folder is refused; nothing is fetched by itself. `tests/orca.rs` shows how to use it, `tests/pull_requests.rs` with `gh`.

With the replay agent alone the server leaves GitHub and Gitea accounts alone and skips following
the pull requests of chats.

A development build looks for new versions of Vanish only at `VANISH_FAKE_RELEASES=<address>`, never on
GitHub. `tests/common/releases.rs` is such a place.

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

An agent step of a workflow that names another computer goes to `/api/peer/steps` there
(`host/steps_elsewhere.rs`): that server starts the turn, waits for it and stops it as for its own
workflows, and the run stays on the server that asks. That server keeps a cancellation until its
peer confirms it. Before the start reply arrives, the peer uses the start's command id to reject
a late delivery or find and stop just the turn it already created. If that reply was lost and
the peer predates cancellation by command id, the stop stays pending until the peer is updated.

`GET /api/ports/<port>` with `Upgrade: vanish-port` passes bytes on to a dev server of this computer.
Only ports in the list of `subscribeDiscoveredLocalServers` answer.

`VANISH_OTHER_COMPUTERS=<file>` replaces Tailscale's list of devices by
`[{"name", "host", "port", "online"?}]`; see `tests/moves.rs` and `tests/elsewhere.rs`.
