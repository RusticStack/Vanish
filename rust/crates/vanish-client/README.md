# vanish-client

The client side of Vanish, shared by the desktop app and Android: the connections to one or several
Vanish servers and every piece of their state, kept once. Plain Rust, no UI. API: [API.md](API.md).

## Covers

- Connection per server over `vanish-rpc`: the `x-vanish-app` header, liveness, the original's
  backoff and status texts, resubscribing without loss or repeats, immediate retry on wake.
- Chat list and projects (snapshot, updates, patches, resume), opened chats (reducer, streamed text,
  older history, release after five minutes), server config and settings.
- Thread commands with the original's optimistic list changes and rollbacks, sending messages
  (new chat, attachments, delivery modes), any request (`call`) and subscription (`watch`).
- The sidebar's logic (`src/sidebar`): rows, sections, order, groups, project folders, menus,
  drags, snooze times, hover cards and search, as pure functions over the snapshots.
- What the file and diff panels show (`src/files`): the tree, text not yet saved and its conflicts,
  patches with their folds and gaps, comments that follow their lines, tables, archives, SQLite,
  notebooks and Mermaid diagrams, as pure functions over what the server or a file gave.
- Browser tabs and Android screens (`src/preview`, `src/device`): pictures over a connection of their
  own while they are shown (`src/viewing.rs`), decoded, and the user's input on its way back.
- A disk cache of list, config, opened chats and the notification position, so they show before
  the connection is up.
- Modes: `Foreground`, `Minimized` (lists and notifications only) and `Background` (one quiet
  connection per server for notifications; its keep-alive and retry pauses come from the app, and
  going offline stops everything).

Replaces, from `packages/client-runtime/src`: `connection/{supervisor,driver,wakeups,model,errors}`,
`rpc/{session,client,protocol,http}` (above `vanish-rpc`), `operations/commands` and `projects`,
`state/{shellReducer,threadReducer,orchestrationV2Projection,environmentShells,environmentThreads,
environmentStreams,threadShellUpdates,threadHistoryMerge,threadCommands,boundedThreadSnapshotHttp}`
and `platform/{persistence,orchestrationCache,shellCacheEncoding,threadCacheEncoding}`.

## Background mode and the server

- Notifications come from `orchestration.subscribeAttention`, Vanish's own stream (see
  `vanish-core/DESIGN.md`); `vanish-contracts` does not have it yet. Today's TypeScript server does
  not either: the server snapshot then carries `notifications_error`.
- The quiet socket asks for `heartbeatSeconds` in its URL: twice the keep-alive, so the server's
  never fires while the client pings, or 0 (none) past the 30 minute limit. `vanish-rpc`'s
  `ServeOptions::from_query` honours it; the TypeScript server does not and sends every 20 s.
- What "no wake-ups" means here is measured by `src/tests.rs`: the client thread's wake-up count
  and the frames on the wire do not move over 12 s in the background.

## Missing or different

- No offline outbox for settle and snooze: without a connection the command fails.
- The deferred-work, compact and dedupe wire options are not used (more bytes, same content).
- No silent-socket HTTP check and no replacement race while resuming.
- The list receives every settled and subagent row; the screen filters.
- Saved connections and their order are the app's to keep; this crate takes `ServerTarget`s.
- No state, commands or subscriptions for pull request and issue pages (dropped). A thread's linked
  pull request and its state are part of the thread and stay current.
- Attachments are uploaded as base64 in one request, without progress.

## Testing

`cargo test` runs against a fake server with recordings of the TypeScript server
(`tests/fixtures`). `cargo test --features ts-server --test ts_server` starts that server from this
repository on a temporary folder with only `Replay (dev)` (set `VANISH_RECORD` to renew the
fixtures). The feature also adds `ServerTarget::bearer`, which the TypeScript server demands.
`--test sidebar` compares the sidebar with the web app's own modules on random servers. It is skipped
without Node or the web app; `VANISH_TS_SERVER` says where the TypeScript server lies, and
`VANISH_SIDEBAR_CASES` and `VANISH_SIDEBAR_SEED` choose the cases.
Measurements: `cargo test --release -- --ignored measure --nocapture`.

## Measured

Windows 11, i7-13700KF, other builds running, release, the fake server in a process of its own on
loopback, 2026-12-23:

| 1,000 chats in the list, one chat of 2,000 messages open | |
| --- | --- |
| Connect to a usable list | 246 ms |
| Open the chat | 414 ms |
| Private memory: before / list / chat open / after streaming | 1.1 / 7.8 / 16.6 / 20.4 MB |
| CPU at 200 streamed pieces per second | 3.8 % of one core, 1,007 notices in 20 s |
| Idle CPU over 5 s | 0.016 s (one clock tick) |

The sidebar, release, on the fast cores while other builds kept the whole processor busy, 2026-12-24.
Medians of 300 runs, the lowest and highest of three rounds
(`cargo test --release -p vanish-client --test sidebar -- --ignored measure --nocapture`):

| 2,000 threads in 60 projects on one server | |
| --- | --- |
| `build`, shelves closed, 203 rows | 0.32 to 0.44 ms |
| `build`, by project in folders, 229 rows | 0.46 to 0.48 ms |
| `build`, shelves open with 100 settled, 384 rows | 0.60 to 0.84 ms |
| `build`, every thread listed, 1,883 rows | 5.5 to 7.0 ms |
| Compare two lists of 203 / 1,883 rows | 0.008 / 0.1 ms |
| `search`, four queries | 5.8 to 8.1 ms |

On the slow cores the same program took three to seven times as long for a list with closed or open
shelves (2.1 to 5.5 ms), and 14 to 36 ms for a search.

Against the TypeScript server (debug build): a usable list 2.7 to 7 s after the first connect to a
server just started, about 200 ms after that; a cached chat was live again 1.7 s after its server
came back.
