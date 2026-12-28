# vanish-client

The client side of Vanish, shared by the desktop app and Android: the connections to one or several
Vanish servers and every piece of their state, kept once. Plain Rust, no UI.

## Covers

- Connection per server over `vanish-rpc`: the `x-vanish-app` header, liveness, backoff and
  status texts, resubscribing without loss or repeats, immediate retry on wake. On desktop
  the first local address lookup and the saved list load run together. An address found
  after the server was replaced cannot redirect its replacement.
- `git::homes` checks the primary and mirror choices, describes branch differences and prepares
  requests to save one mirror tip or download large files. The panel asks for comparisons on
  open, refresh and successful push. A status subscription never polls the mirror.
- A visible machine card holds a `GaugeWatch`. Its server hears about it through the existing
  activity report, even without keyboard focus. Hidden apps stop renewing activity and drop
  the config stream. Attention and connection keep-alives follow their own rules.
- Chat list and projects (snapshot, updates, patches, resume), opened chats (reducer, streamed text,
  older history, release after five minutes), server config and settings. The skills and commands
  of a folder are asked for by the composer that shows it (`composer/folder`).
  During streaming, each snapshot shares the message and turn item indexes and keeps one
  changing record beside each. Completion, an update to a different record or a history
  merge puts that value back in its original position.
- UI requests enter one FIFO queue without waiting. There is room for 4,096 ordinary
  requests plus 512 control slots and 64 for interrupts and replies to questions. An open
  subscription reserves its close at the same time. Commands refused at capacity return
  `CommandError::Busy`, and the last focus and activity updates travel separately.
- Thread commands with optimistic list changes and rollbacks, sending messages (new chat,
  attachments, delivery modes), any request (`call`) and subscription (`watch`). Settling and
  snoozing wait on disk for a server that is away (`later.rs`). The app gives `state_dir`
  a home outside the cache. An offline command keeps its id through a restart, even if the
  list has been evicted. Older lists give up these commands only after the new file is safe.
- Before dispatch the composer saves the destination, message id, text, context and local file
  references to `unsent.json`. A retry reuses each unresolved chat and message id
  (`composer/kept.rs`).
- Uploads of attachments over HTTP, three at a time for each server, with their progress
  (`composer/upload`).
- The sidebar's logic (`src/sidebar`): rows, sections, order, groups, projects with their workspaces, menus,
  drags, snooze times, hover cards and search, as pure functions over the snapshots.
- What the file and diff panels show (`src/files`): the tree, text not yet saved and its conflicts,
  patches with their folds and gaps, comments that follow their lines, tables, archives, SQLite,
  notebooks and Mermaid diagrams, as pure functions over what the server or a file gave.
- Browser tabs and Android screens (`src/preview`, `src/device`): pictures over a connection of their
  own while they are shown (`src/viewing.rs`), decoded, and the user's input on its way back.
- A disk cache of list, config, opened chats and the notification position, so they show before
  the connection is up. One writer takes current references once it is free and encodes them
  off the client thread. Local timeline items are stored once. The cache keeps up to 128
  recently saved chat files across servers (192 MiB total, 16 MiB per chat). The app keeps
  up to 12 recently closed chats for a quick return, using 48 MiB of estimated encoded data
  as a second limit. These limits apply only to reconstructible views.
- Modes: `Foreground`, `Minimized` (lists and notifications only) and `Background` (one quiet
  connection per server for notifications; its keep-alive and retry pauses come from the app, and
  going offline stops everything).

Saved connections and their order are the app's to keep; this crate takes `ServerTarget`s.

## Background mode and the server

- Notifications come from `orchestration.subscribeAttention`. When the server refuses it, the server
  snapshot carries `notifications_error`.
- The quiet socket asks for `heartbeatSeconds` in its URL: twice the keep-alive, so the server's
  never fires while the client pings, or 0 (none) past the 30 minute limit. `vanish-rpc`'s
  `ServeOptions::from_query` honours it.
- What "no wake-ups" means here is measured by `src/tests.rs`: the client thread's wake-up count
  and the frames on the wire do not move over 12 s in the background.

## Testing

`cargo test` runs against a fake server with recorded payloads (`tests/fixtures`). `--test sidebar`
compares the sidebar with recorded random servers. The client against the real server is tested in
`vanish-server` (`tests/client.rs`).

Measurements: `cargo test --release -- --ignored measure --nocapture`, for the sidebar with
`--test sidebar`. Take the fast cores and nothing else running: on the slow ones a list takes three
to seven times as long.

`cargo test --release -p vanish-client --lib tests::measure::profile_publications -- --ignored --exact --nocapture`
replays 200 deltas per second of virtual time in one and three long chats, with and without a
reader holding the previous snapshot. It compares each result with the full projection and reports
copy counts, reducer times, editor input bytes and line-count times. These timings exclude NSH,
transport and rendering.
