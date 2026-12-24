# vanish-client API

Plain Rust. One `Client` owns every piece of server state on its own thread; the UI thread sends
requests (all return at once) and reads cheap snapshots. No async runtime is needed outside.

```rust
use vanish_client::{Client, ChatKey, Options, SendMessage, ServerKey, ServerTarget, ThreadCommand};

let client = Client::start(Options {
    cache_dir: Some(data_dir.join("cache")),
    on_changes: Box::new(|| signal_ui_thread()), // only signals; then call take_changes()
    ..Options::default()                          // frame 16 ms, creation_source "web"
})?;

let server = ServerKey::new("this-pc");
client.add_server(ServerTarget::new(server.clone(), "This PC", "ws://127.0.0.1:3773"));

// On the UI thread, after on_changes:
let changes = client.take_changes();
for (key, what) in &changes.servers {
    let Some(snapshot) = client.server(key) else { continue };   // removed
    if what.connection { show(snapshot.connection.phase, snapshot.connection.text()); }
    for id in &what.chats { update_row(id, &snapshot.chats.threads[id]); }
    for id in &what.chats_removed { drop_row(id); }               // chats_reset: redraw all
}
for (key, what) in &changes.chats {
    let Some(chat) = client.chat(key) else { continue };          // released
    if let Some(data) = &chat.data {
        for (row, item) in data.timeline() { /* rows, oldest first */ }
    }
    for appended in &what.appended { /* append appended.range (bytes) of appended.target */ }
}

let chat = ChatKey::new(server.clone(), "thread-id");
client.open_chat(chat.clone());             // cached first, then live; close_chat() when gone
client.load_earlier(chat.clone());          // while chat.has_more_history

let (message_id, sent) = client.send_message(server.clone(), SendMessage {
    thread: chat.thread.clone(),            // vanish_client::new_id() + new_chat for a new one
    text: "hello".into(),
    ..SendMessage::default()
});
let done = client.thread_command(chat, ThreadCommand::Archive);  // Pending<T>: await or .wait()
```

A `Pending` resolves after the snapshots show the command's outcome, a rollback included.

Settling and snoozing work while a server is away: the list shows them, they are kept on disk with
it, and they are sent once the list is live again, unless the thread went on in the meantime. A
`Receipt` with `cancelled` says that an opposite command took such a wish back before the server
heard of it; what else an undo would restore is then already as it was.

## Snapshots

- `servers()` / `server(key)`: `ServerSnapshot { key, label, this_machine, url, connection, config, chats }`.
  `chats` is the list: `status`, `error`, `threads` (id to shell row, server order) and `projects`.
- `chat(key)`: `ChatSnapshot { status, error, data, has_more_history, loading_history, history_error,
  pending }`. `pending` are sent messages the chat does not show yet; draw them after the rows.
- `data: chat::ChatData`: the thread, `runs`, `messages`, `turn_items`, `plans`,
  `runtime_requests` and the rest by id, plus `rows` (`timeline()`). Record types are
  `vanish_client::contracts::*`.

Snapshots are `Arc`s: cloning and holding one is cheap, and it never changes under you.

## Modes and notifications

```rust
client.set_mode(Mode::Minimized);        // lists and notifications; chats and feeds stop
client.set_mode(Mode::Background(Quiet { // Android in the background: one quiet connection
    keep_alive: Duration::from_secs(240),
    retry: vec![Duration::from_secs(5), Duration::from_secs(60)], // the last repeats; none: wait
}));
client.wake(Wake::Offline);              // from the platform's network callback: stops everything
client.wake(Wake::Online);               // connects again at once
client.set_mode(Mode::Foreground);       // catches up once, from where each list and chat stopped

for notice in client.take_changes().notifications {   // out of the foreground only
    match notice.attention {
        Attention::Cleared => take_down(&notice.server, notice.clears), // answered elsewhere
        kind => notify(&notice.server, &notice.thread, notice.sequence, kind, &notice.title, &notice.text),
    }
}
```

In `Background` nothing wakes the client but that connection: no subscriptions, no timers, no
config. Commands still work (approve from a notification). The server snapshot keeps the last list
(`Cached`); `notifications_error` says when a server cannot send notifications. Set the mode before
`add_server` when the app starts in the background, and give `Options::cache_dir` so that a restart
does not repeat notifications. `Notification::origin` names another server when `server` only passes
its items on.

## Where a server may be

`ServerTarget::reach` decides which addresses a connection may open, after the name is resolved:
`Reach::Tailnet` (what a phone uses) opens nothing outside Tailscale's own ranges. `client.look(url,
reach)` asks an address once, before it is added: who answers there (`Found`), or why nobody does
(`Trouble`, one variant for each thing the user can change). It keeps nothing.

## Change notices

Coalesced to at most one publication per `Options::frame`; `on_changes` fires only when the last
ones have been taken.

- `Changes { server_list, servers, chats, feeds, notifications }`
- `ServerChanges { connection, config, list_status, projects, chats_reset, chats, chats_removed }`
- `ChatChanges { reset, status, thread, activity, timeline, messages, items, appended }`.
  `timeline`: rows were added, removed or moved. `messages` / `items`: ids to redraw.
  `appended`: text that only grew (`Message`, `Item` or `Plan` id and the new byte range).
  `reset`: redraw the chat.

## Sidebar

Pure functions over the snapshots, for the UI thread. No clock and no state: the time comes in with
the options.

```rust
use vanish_client::sidebar::{self, Act, List, ListOptions};

let list: List = sidebar::build(&servers, &options);  // rows top to bottom; list.empty says why none
if let Some(at) = list.changes_at { wake_at(at); }    // a thread wakes, a grace period ends

let menu = sidebar::menu(&servers, &chosen, now);     // one chat or a mixed selection
let plan = sidebar::act(&servers, &chosen, now, Act::Settle);
send(plan.commands, plan.in_order);                   // (ChatKey, ThreadCommand)
offer_undo(plan.undo);                                // empty where there is none
let next = sidebar::after_parking(&list, &parked, &open); // where to go; None: a new chat
```

- Rows keep their `key` while they stand for the same thing, and stay equal while a chat streams.
- `projects` (filter, new chat, palette) and `details` (hover card).
- `snooze::{presets, pick, custom, wake_label}` take a `Zone` (UTC offset, 12 or 24 hours).
- `drop::target` and `drop::commands` (a `Plan` too) for a dragged thread or group, `drop::folder`
  for the manual project order, `drop::project` and `drop::move_to` for a thread dropped on a
  folder. The rows `drop::PINNED_LABEL` and `drop::ACTIVE_LABEL` are the screen's, shown during a
  drag.
- `groups::{pin, settle, snooze, wake, dissolve}` give a `Plan` for a whole group,
  `groups::{add, join, leave, edit}` only commands.
- Settling, snoozing, unpinning and archiving can be undone, wherever they come from. An undo no
  longer fits once the same chat was settled, pinned, snoozed or moved again.
- `search::search` ranks threads, with what `orchestration.searchThreads` found in messages;
  `search::{projects, names}` rank the palette's other rows.

## Everything else

- `call::<M>(server, &input)` sends any request of `vanish_contracts::methods`.
- `watch::<M>(server, &input)` returns a `Feed<M::Output>`; when `changes.feeds` has its `id`,
  drain it with `try_next()`. `Restarted` means the values start over. Dropping it unsubscribes.
- `perform::<M>(server, &input)` is for a stream that changes something (a Git action): sent once,
  goes on while the window is minimised, and fails instead of starting again on a lost connection.
- `retry(server)`, `wake(Wake::..)` (app to front, resume, network), `remove_server(server)`.
