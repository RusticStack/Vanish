# vanish-native

What the TSX of the app gets from Rust. `vanish-client` holds the state of every server and runs on a thread of its own; this crate reads it on NSH's thread and hands TSX small pieces. Types for TSX are generated from the Rust ones: never write them twice.

## How a change reaches the screen

1. The client applies what a server sent and, at most once per 16 ms, wakes NSH's thread.
2. `live::run` takes the set of changes (which chats, which connections, not their content) and asks every part it concerns to read its snapshot again. A part nobody listens to is only marked, not read.
3. A part compares with what TSX has. The composer and Git remotes send an empty notification so each listener reads the latest value once. Lists send splices and the keys whose content changed.
4. `src/shell/live.ts` turns that into signals. Only what reads a changed signal is drawn.

While nothing changes, nothing runs. TSX never sees JSON and keeps no copy.

Windows showing the same composer share its parts. Closing the last one releases them. Unsent input, choices, attachments and pending work stay with the chat or answer they belong to.

The sidebar resolves keyboard destinations and ranges in its ordered Rust list. TSX gets the keys for focus, scrolling and selection. Changes to a draft preview or a project picture update just that row.

## Adding an area

One file `src/<area>.rs` with a `#[module]`, two lines in `lib.rs` (`mod <area>;` and `.module::<area::Area>()` in `native`), and one file in the area's folder that turns the module into signals. Pure logic (grouping, sorting, words) goes in a crate under `rust/`, where it is tested without a screen. `threads.rs` is a complete example.

### A value

For anything small. `touches` says which changes can alter it; `read` builds it. TSX hears about it only when it differs.

```rust
thread_local! {
    static LABELS: LiveValue<Vec<String>> = LiveValue::new(
        |changes| changes.server_list,
        |client| client.servers().iter().map(|server| server.label.clone()).collect(),
    );
}

#[module]
impl Area {
    /// The names of the servers.
    pub fn now() -> Vec<String> {
        LABELS.with(LiveValue::now)
    }
    /// Hears every later state.
    pub fn on_change(#[args(labels)] listener: Callback<Vec<String>>) -> Stop {
        LABELS.with(|labels| labels.on_change(listener))
    }
}
```

```ts
const labels = liveValue(Area);           // Accessor<string[]>
```

### A list

For anything that can be long. `read` returns the rows in order by key; they stay in Rust. Give each row what is cheap to clone and compare: `Same(arc)` compares by pointer. `row` builds the small struct TSX sees, only for the rows it draws. When something besides the client's state decides about the rows (a filter, a folded section), keep it in a `thread_local` too and call `refresh()` after changing it.

```rust
thread_local! {
    static ALL: LiveList<Same<ThreadShell>> = LiveList::new(|changes| …, |client| …);
}
pub fn keys() -> Vec<SharedString> { ALL.with(LiveList::keys) }
pub fn row(key: String) -> Option<Thread> { ALL.with(|all| all.row(&key)).map(|row| Thread::from(&*row.0)) }
pub fn on_change(#[args(change)] listener: Callback<ListChange>) -> Stop { ALL.with(|all| all.on_change(listener)) }
```

```tsx
const threads = liveList(Area);
<List each={threads.keys()}>
  {(key) => <ListRow title={threads.row(key()).title} />}
</List>
```

Pass `keys()` itself to `each`: `List` then keeps the cells, their height and the scroll place of everything that stayed. Read `threads.row(key())` where it is used, not once at the top. `threads.find(key)` is for a key that may not be in the list.

`liveList` keeps 512 recent reads. A reader also holds its own row until it runs again or goes away. A departing cell can still draw its last frame with `row` while `find` already sees that the row is gone. Keep choices such as folds separately, keyed by chat.

Both `liveValue` and `liveList` follow for as long as the component or effect that makes them, as every listener of nsh does. What one component shows is made in it. What the whole app reads is made while its module loads: made at the first use (`data ??= …`) it belongs to whoever asked first, and stops hearing changes with that one, without an error.

### A command

`live::command` sends and waits. The error is the text for the user.

```rust
/// Snoozes a thread until a time in epoch milliseconds.
pub async fn snooze(server: String, thread: String, until: f64) -> Result<(), String> {
    live::command(|client| client.thread_command(chat, ThreadCommand::Snooze { … })).await?;
    Ok(())
}
```

```ts
await attempt("Could not snooze the thread", Area.snooze(server, thread, until)); // false: it failed, and a notice said why
```

Thread commands show their effect at once and take it back when they fail. Any other method of the protocol is `client.call::<Method>(server, &input)`.

### A subscription

A stream of the protocol that belongs to one screen. It is folded into a small state and ends when the screen's class instance is dropped.

TSX makes one with `new Terminals(server)`; registered with `.class::<area::Terminals>()`.

```rust
/// The terminals of one chat.
#[class]
pub struct Terminals(LiveFeed<Vec<Terminal>>);

#[class]
impl Terminals {
    /// Subscribes on a server.
    pub fn new(server: String) -> Self {
        Self(LiveFeed::new::<SubscribeTerminalMetadata>(ServerKey::new(server), &input, |state, event| match event {
            FeedEvent::Value(value) => …,
            FeedEvent::Restarted => state.clear(), // connected again: the values start over
            FeedEvent::Failed(error) => …,
        }))
    }
    // now() and on_change() as above
}
```

### Anything else

`live::client()` is the client, `live::listen` calls a function with every set of changes, `live::open_chat` opens one chat and calls a function with its changes until the returned value is dropped. All on NSH's thread: do nothing slow there. A thread of your own may hold a `Feed`.

### Listeners of your own

Call them with `live::tell(&listener, value)`, never with `listener.post(value)`; clippy refuses that. nsh puts what a function without a result posts in front of what a later call of the same turn posted, so TSX could hear the new value first and keep the old one. `tell` keeps the order in which things were said. The parts above use it.

### Work that goes on after a call

`live::keep_running(work)` for whatever must go on after a function called from TSX has returned: await what it gives, `cancel()` it, or drop it and the work goes on. nsh's `spawn` is for native components and panics in such a call.

The file viewer draws Mermaid diagrams on a blocking worker (`src/files/diagram.rs`). Keeping
the SVG renderer here lets the client and server tests run without building it.

## The local log

`Diagnostics` writes starts, normal ends and Rust panics to a local file, and tells whether the last run broke off. The panic hook is installed when the module loads and writes the message (quoted data removed, 300 characters), the place and a backtrace (16 KiB). A lock on `session.lock` tells a second instance from a run that did not end. Nothing is sent anywhere, and no chat text belongs in it. Headless tests write no log unless `VANISH_LOG_DIR` is set. A crash outside Rust leaves no entry; the next start says that the run broke off.

## Invented data

`VANISH_FIXTURES=1`, and every headless test, shows `src/fixtures` and starts no client. An area whose module is not behind `client()` checks `Live.fixtures()` in one place and uses `fixtureList(rows, keyOf)` or a signal instead.

`VANISH_SERVER=ws://127.0.0.1:<port>` connects to that server instead of the one of this computer; more addresses after a comma are more computers. `cargo run --example fake_server -- 2000 3` (in `rust/`, package `vanish-client`) is a server with 2,000 invented threads of which 3 stream; `scripts/live-test.sh` runs `Live.test.tsx` against it.
