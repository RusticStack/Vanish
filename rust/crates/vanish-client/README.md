# vanish-client

The client side of Vanish, shared by the desktop app and Android: the connections to one or several
Vanish servers and every piece of their state, kept once. Plain Rust, no UI.

## Covers

- Connection per server over `vanish-rpc`: the `x-vanish-app` header, liveness, backoff and
  status texts, resubscribing without loss or repeats, immediate retry on wake. On desktop
  the first local address lookup and the saved list load run together. An address found
  after the server was replaced cannot redirect its replacement.
  `set_remote_servers` compares the desired addresses and tunnel generations on the client
  thread. Renames leave the socket alone. A reopened tunnel can reclaim its previous port.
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
  merge puts that value back in its original position. A jump merges disjoint older pages
  together. Pages that share rows keep those rows as anchors and merge one at a time.
- UI requests enter one FIFO queue without waiting. There is room for 4,096 ordinary
  requests plus 512 control slots and 64 for interrupts and replies to questions. An open
  subscription reserves its close at the same time. The first editor of a queued message
  also reserves its release, which goes out when the last editor closes. Commands refused
  at capacity return `CommandError::Busy`. Mode, focus and activity updates travel separately.
- Thread commands with optimistic list changes and rollbacks, sending messages (new chat,
  attachments, delivery modes), any request (`call`) and subscription (`watch`). Settling and
  snoozing wait on disk for a server that is away (`later.rs`). The app gives `state_dir`
  a home outside the cache. The file keeps the confirmed environment id even after the last
  command has run. An offline command keeps its id through a restart and cache eviction.
  Lists, chats and notification positions carry the environment id too. A new connection
  checks it before any replay. A different server at the same address leaves the old
  choices intact. The original server can receive them again when it returns.
  Older lists beside their original config can be shown offline but need a full snapshot.
  Commands with no evidence of their server stay untouched for recovery.
  The desktop calls `Client::local_server` once at startup. A confirmed change of local
  server saves a separate key in `local-server.json` for the next run. Selecting a known
  server restores its own key. An open editor never changes its destination.
  Each attempt waits for a synchronized list, checks the row again after the durable write
  and tells the server which run the user saw. The next attempt saves the previous receipt
  together with its own id, with a final write when the queue drains.
  Acknowledged messages waiting for their stream echo leave the display when its last
  reader closes. Sends still in flight keep their chat.
- Before dispatch the composer saves the destination, message id, text, context and local file
  references to `unsent.json`. A retry reuses each unresolved chat and message id
  (`composer/kept.rs`).
- Uploads of attachments over HTTP, three at a time for each server, with their progress
  (`composer/upload`).
- The sidebar's logic (`src/sidebar`): rows, sections, order, groups, projects with their workspaces, menus,
  drags, snooze times, hover cards and search, as pure functions over the snapshots.
- What the file and diff panels show (`src/files`): the tree, text not yet saved and its conflicts,
  patches with their folds and gaps, comments that follow their lines, tables, archives, SQLite,
  notebooks and the choice of viewer. The app draws Mermaid diagrams in `vanish-native`.
  An uncertain save keeps the editor text, including an undo. A retry accepts only the base
  and distinct revisions the editor could have written. A disk error or 32 distinct unconfirmed
  revisions require a fresh read before another save. If that read fails, reopening the tab
  or retrying checks again. Unexpected contents need a user choice.
  A visible comparison requests up to four groups of patches at once, starting near the view.
  The client reads every patch in the reply. A file with changed lines that the server left
  out of a group gets a separate request. Hidden comparisons keep their results and start
  no new reads.
- Browser tabs and Android screens (`src/preview`, `src/device`): pictures over a connection of their
  own while they are shown (`src/viewing.rs`), decoded, and the user's input on its way back.
- A disk cache of list, config, opened chats and the notification position, so they show before
  the connection is up. One writer takes current references once it is free and encodes them
  off the client thread. The list and config save independently. Resolving a project
  changes the list even when the sequence stays the same. A file lock protects one staging
  file per server, which the next write or cache inventory can reclaim after a crash.
  At most two display reads run at once. A selected chat can go straight to a live server
  when both readers are busy. Local timeline items are stored once. The cache keeps up to 128
  recently saved chat files across servers (192 MiB total, 16 MiB per chat). The app keeps
  up to 12 recently closed chats for a quick return, using 48 MiB of estimated encoded data
  as a second limit. These limits apply only to reconstructible views.
- The app chooses `Foreground`, `Minimized` (lists and notifications only), `Background` (one
  quiet connection per server for notifications), or `Parked` (no connections). Android parks a
  hidden app when notifications are disabled, denied or the service stops. A quiet connection
  uses the app's keep-alive and retry pauses. It never replays requests. A lost request waits
  for the server to synchronize or become unavailable without checking a timer.

Saved connections and their order are the app's to keep; this crate takes `ServerTarget`s.

## Background mode and the server

- Notifications come from `orchestration.subscribeAttention`. When the server refuses it, the server
  snapshot carries `notifications_error`.
- Before subscribing, the quiet connection checks `server.probe` on the same socket. On an
  older server that omits its id, it takes the first config and closes that subscription.
  The foreground uses its normal config stream with no additional request.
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
