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

## Change notices

Coalesced to at most one publication per `Options::frame`; `on_changes` fires only when the last
ones have been taken.

- `Changes { server_list, servers, chats, feeds, notifications }`
- `ServerChanges { connection, config, list_status, projects, chats_reset, chats, chats_removed }`
- `ChatChanges { reset, status, thread, activity, timeline, messages, items, appended }`.
  `timeline`: rows were added, removed or moved. `messages` / `items`: ids to redraw.
  `appended`: text that only grew (`Message`, `Item` or `Plan` id and the new byte range).
  `reset`: redraw the chat.

## Everything else

- `call::<M>(server, &input)` sends any request of `vanish_contracts::methods`.
- `watch::<M>(server, &input)` returns a `Feed<M::Output>`; when `changes.feeds` has its `id`,
  drain it with `try_next()`. `Restarted` means the values start over. Dropping it unsubscribes.
- `perform::<M>(server, &input)` is for a stream that changes something (a Git action): sent once,
  goes on while the window is minimised, and fails instead of starting again on a lost connection.
- `retry(server)`, `wake(Wake::..)` (app to front, resume, network), `remove_server(server)`.
