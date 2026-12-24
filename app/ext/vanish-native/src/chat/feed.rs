//! The rows of one open chat, what the user opened in it, and what changed.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::SystemTime;

use nsh_core::prelude::*;
use vanish_client::chat::ChatData;
use vanish_client::chat::pending_handoff;
use vanish_client::contracts::{
    AssetResource, Empty, OrchestrationV2Command, OrchestrationV2ForceStopThreadInput,
    OrchestrationV2ForceStopThreadResultOutcome as Outcome, OrchestrationV2GetTurnItemInput,
    OrchestrationV2ThreadProjection, OrchestrationV2TurnItem as Item, ProjectWriteFileInput,
    WorktreeSetupCancelInput, WorktreeSetupSnapshot, WorktreeSetupSubscribeInput, methods,
};
use vanish_client::{
    ChatChanges, ChatKey, ChatSnapshot, Client, Feed, FeedEvent, History, ServerKey,
    ServerSnapshot, SyncStatus, TextTarget, ThreadCommand,
};
use vanish_timeline::{
    ChatContext, FoldRef, RowKind, Settings, Timeline, TimestampFormat, ToolCallVisibility, Update,
    View,
};

use super::about::{self, ChatOrigin};
use super::begin::{self, ChatHandoff, ChatStarting};
use super::copies::{self, ChatCopied, ChatReply};
use super::detail::{self, ChatMissing};
use super::folder::{self, ChatMissingFolder};
use super::links::{self, ChatLinked};
use super::mcp_icons::{self, McpIcons};
use super::media;
use super::named::{ChatNamed, Names};
use super::overview::{self, ChatHit, ChatMark};
use super::quotes::{self, ChatQuote};
use super::restart;
use super::rewind::{self, ChatRewindFiles, ChatTakenBack, Rewind};
use super::rows::{self, ChatRow, ChatTurn, number, shared, wire};
use super::sign_in::{self, ChatWithoutSignIn};
use super::source::{self, Seen};
use super::standing::{self, ChatNeeds, ChatRest, ChatRestKind, ChatStop, ChatWaiting};
use crate::live::{self, ListChange, Listening, Splice};

/// How clock times are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatClock {
    System,
    #[prop(rename = "12-hour")]
    TwelveHours,
    #[prop(rename = "24-hour")]
    TwentyFourHours,
}

/// Which tool calls the chat shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatToolCalls {
    ShowAll,
    HideSuccessful,
    HideAll,
    Zen,
}

/// What a press opens or closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatFoldKind {
    Turn,
    Attempt,
    Group,
    Line,
}

/// What a picture or file is to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatAssetKind {
    /// Sent with a message.
    Attachment,
    /// A file of the server's machine.
    File,
    /// Part of what a tool printed.
    Output,
}

/// Where a picture or file is loaded from.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatAddress {
    pub url: String,
    /// Until when it is good. Epoch milliseconds.
    pub expires_at: f64,
}

/// The state of a chat besides its rows.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ChatState {
    /// Its content is here, from the server or from the last time.
    pub loaded: bool,
    /// It is up to date with the server.
    pub live: bool,
    /// How many milliseconds the clock of its server is ahead.
    pub clock_ahead: f64,
    pub deleted: bool,
    /// Why it could not be loaded or kept up to date.
    pub error: Option<SharedString>,
    pub has_earlier: bool,
    pub loading_earlier: bool,
    pub earlier_error: Option<SharedString>,
    pub working: bool,
    /// The run a stop ends.
    pub running_run: Option<SharedString>,
    /// The provider that has not answered yet.
    pub starting: Option<ChatStarting>,
    /// How the newest turn stands.
    pub turn: Option<ChatTurn>,
    /// The run that `turn` is about, or the request it waits for.
    pub turn_of: Option<SharedString>,
    /// What the agent failed at.
    pub problem: Option<SharedString>,
    /// The folder of the chat, when the last turn did not find it.
    pub missing: Option<ChatMissingFolder>,
    /// What this chat belongs to.
    pub origin: Option<ChatOrigin>,
    /// The newest message sent from here, while it is on its way.
    pub sent: Option<SharedString>,
    /// The newest message of the agent after which it went on.
    pub last_said: Option<SharedString>,
    /// Counts how the names a text may use have changed.
    pub names: f64,
    /// How many messages wait for the turn to end.
    pub queued: f64,
    pub needs: Option<ChatNeeds>,
    pub stop: Option<ChatStop>,
    pub waiting: Option<ChatWaiting>,
    /// What only the user can finish.
    pub yours: Option<ChatWaiting>,
    pub rest: Option<ChatRest>,
}

/// Something the server left out of an item, asked for when its line is opened.
enum Fetched {
    Loading,
    Whole(Arc<Item>),
    Failed(String),
    /// The server no longer has it.
    Gone,
}

struct Listeners<T> {
    next: Cell<u64>,
    all: RefCell<Vec<(u64, Callback<T>)>>,
}

impl<T: JsValue + Clone + 'static> Listeners<T> {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            next: Cell::new(0),
            all: RefCell::new(Vec::new()),
        })
    }

    fn add(self: &Rc<Self>, listener: Callback<T>) -> Stop {
        let id = self.next.get();
        self.next.set(id + 1);
        self.all.borrow_mut().push((id, listener));
        let listeners = Rc::downgrade(self);
        Stop::new(move || {
            if let Some(listeners) = listeners.upgrade() {
                listeners.all.borrow_mut().retain(|(held, _)| *held != id);
            }
        })
    }

    fn post(&self, value: &T) {
        for (_, listener) in self.all.borrow().iter() {
            live::tell(listener, value.clone());
        }
    }
}

/// What the user opened in a chat, kept until the app ends.
#[derive(Default, Clone)]
struct Kept {
    view: View,
    opened: HashSet<String>,
}

thread_local! {
    static KEPT: RefCell<HashMap<ChatKey, Kept>> = RefCell::new(HashMap::new());
}

struct Open {
    /// None for a sample.
    chat: Option<ChatKey>,
    timeline: Timeline,
    settings: Settings,
    view: View,
    /// Lines of work the user opened, by entry id.
    opened: HashSet<String>,
    fetched: HashMap<String, Fetched>,
    /// Where each key is in the timeline's rows.
    places: HashMap<Arc<str>, usize>,
    loaded: bool,
    /// The newest run and its status.
    latest: Option<(String, String)>,
    /// The newest run, when it failed while its workspace was prepared.
    retry_run: Option<String>,
    /// The chat can start again without its worktree.
    can_go_local: bool,
    seen: Seen,
    /// Bytes of each streaming text the timeline has.
    lengths: HashMap<String, usize>,
    setup: Option<Arc<WorktreeSetupSnapshot>>,
    client: vanish_timeline::ClientState,
    names: Names,
    mcp_icons: McpIcons,
    state: ChatState,
}

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(chat) = self.chat.take() {
            let kept = Kept {
                view: std::mem::take(&mut self.view),
                opened: std::mem::take(&mut self.opened),
            };
            KEPT.with(|all| all.borrow_mut().insert(chat, kept));
        }
    }
}

impl Open {
    fn new(chat: Option<ChatKey>) -> Result<Self, String> {
        let settings = Settings {
            time_zone: jiff::tz::TimeZone::system()
                .iana_name()
                .unwrap_or_default()
                .to_owned(),
            windows_host: cfg!(windows),
            ..Settings::default()
        };
        let mut timeline = Timeline::new(settings.clone())
            .or_else(|_| Timeline::new(Settings::default()))
            .map_err(|error| error.to_string())?;
        let kept = chat
            .as_ref()
            .and_then(|chat| KEPT.with(|all| all.borrow().get(chat).cloned()));
        let kept = kept.unwrap_or_default();
        timeline.set_view(kept.view.clone());
        Ok(Self {
            chat,
            timeline,
            settings,
            view: kept.view,
            opened: kept.opened,
            fetched: HashMap::new(),
            places: HashMap::new(),
            loaded: false,
            latest: None,
            retry_run: None,
            can_go_local: false,
            seen: Seen::default(),
            lengths: HashMap::new(),
            setup: None,
            client: vanish_timeline::ClientState::default(),
            names: Names::default(),
            mcp_icons: McpIcons::default(),
            state: ChatState::default(),
        })
    }

    /// Adds what the timeline changed to a change for TSX, in keys.
    fn apply(&mut self, update: &Update, change: &mut ListChange) {
        if update.is_empty() {
            return;
        }
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let first = change.splices.len();
        for &at in update.removed.iter().rev() {
            match change.splices[first..].last_mut() {
                Some(last) if last.at == count(at + 1) => {
                    last.at = count(at);
                    last.removed += 1;
                }
                _ => change.splices.push(Splice {
                    at: count(at),
                    removed: 1,
                    keys: Vec::new(),
                }),
            }
        }
        let removals = change.splices.len();
        let rows = self.timeline.rows();
        for &at in &update.inserted {
            let Some(row) = rows.get(at) else { continue };
            match change.splices[removals..].last_mut() {
                Some(last) if last.at as usize + last.keys.len() == at => {
                    last.keys.push(shared(&row.key))
                }
                _ => change.splices.push(Splice {
                    at: count(at),
                    removed: 0,
                    keys: vec![shared(&row.key)],
                }),
            }
        }
        let changed = update.changed.iter().filter_map(|&at| rows.get(at));
        change.changed.extend(changed.map(|row| shared(&row.key)));
        if change.splices.len() > first {
            let keys = rows.iter().enumerate();
            self.places = keys.map(|(at, row)| (Arc::clone(&row.key), at)).collect();
        }
    }

    fn show(&mut self, change: &mut ListChange) {
        let update = self.timeline.set_view(self.view.clone());
        self.apply(&update, change);
    }

    fn set_settings(&mut self, change: &mut ListChange) {
        // The time zone was accepted before, so nothing here can fail.
        if let Ok(update) = self.timeline.set_settings(self.settings.clone()) {
            self.apply(&update, change);
        }
    }

    fn row(&self, key: &str) -> Option<ChatRow> {
        let row = self.timeline.rows().get(*self.places.get(key)?)?;
        let known = self
            .chat
            .as_ref()
            .and_then(|chat| Some((live::client()?, chat)));
        let title_of = |thread: &str| {
            let (client, chat) = known.as_ref()?;
            let server = client.server(&chat.server)?;
            Some(server.chats.threads.get(thread)?.title.clone())
        };
        let server_of = |environment: &str| {
            let (client, chat) = known.as_ref()?;
            about::server_of(client, &chat.server, environment)
        };
        let detail_of = |entry: &vanish_timeline::WorkEntry| {
            let item = &entry.source.item;
            match self.fetched.get(&*entry.id) {
                Some(Fetched::Whole(item)) => detail::of(&self.timeline, entry, item),
                Some(Fetched::Failed(error)) => {
                    let message = shared(format!("Couldn't load output: {error}"));
                    let failed = true;
                    let missing = ChatMissing { message, failed };
                    detail::without_rest(&self.timeline, entry, Some(missing))
                }
                Some(Fetched::Gone) => {
                    let message = "Output is no longer available.".into();
                    let failed = false;
                    let missing = ChatMissing { message, failed };
                    detail::without_rest(&self.timeline, entry, Some(missing))
                }
                Some(Fetched::Loading) => detail::without_rest(&self.timeline, entry, None),
                None if self.chat.is_some() && detail::left_out(item) => {
                    detail::without_rest(&self.timeline, entry, None)
                }
                None => detail::of(&self.timeline, entry, item),
            }
        };
        let server = known
            .as_ref()
            .and_then(|(client, chat)| client.server(&chat.server));
        let config = server.as_ref().and_then(|server| server.config.as_deref());
        let context = rows::Context {
            providers: config.map_or(&[], |config| &config.providers),
            timeline: &self.timeline,
            opened: &self.opened,
            now: now(),
            zone: &self.settings.time_zone,
            requests: &self.client.subagent_requests,
            retry_run: self.retry_run.as_deref(),
            can_go_local: self.can_go_local,
            title_of: &title_of,
            server_of: &server_of,
            detail_of: &detail_of,
            mcp_icons: &self.mcp_icons,
        };
        Some(context.row(row))
    }

    /// The row that shows a line of work.
    fn row_of_line(&self, id: &str) -> Option<SharedString> {
        let holds = |kind: &RowKind| matches!(kind, RowKind::Work(work) if work.entries.iter().any(|entry| *entry.id == *id));
        let row = self
            .timeline
            .rows()
            .iter()
            .rev()
            .find(|row| holds(&row.kind))?;
        Some(shared(&row.key))
    }

    /// Has some kinds of rows read again.
    fn redraw(&self, change: &mut ListChange, which: impl Fn(&RowKind) -> bool) {
        let rows = self.timeline.rows().iter();
        let rows = rows.filter(|row| which(&row.kind));
        change.changed.extend(rows.map(|row| shared(&row.key)));
    }

    /// The rows that name models, for when the accounts of the server changed.
    fn renamed(&self, change: &mut ListChange) {
        self.redraw(change, |kind| match kind {
            RowKind::Event(event) => matches!(event.source.item, Item::Handoff(_)),
            RowKind::Message(message) => {
                matches!(&message.source.item, Item::UserMessage(item) if item.model_switch.is_some())
            }
            _ => false,
        });
    }

    /// Takes over what a server sent.
    fn hear(
        &mut self,
        client: &Client,
        snapshot: &ChatSnapshot,
        changes: &ChatChanges,
    ) -> ListChange {
        let mut change = ListChange::default();
        let batch = self.timeline.begin();
        self.take(client, snapshot, changes, &mut change);
        let update = self.timeline.finish(batch);
        self.apply(&update, &mut change);
        change
    }

    fn take(
        &mut self,
        client: &Client,
        snapshot: &ChatSnapshot,
        changes: &ChatChanges,
        change: &mut ListChange,
    ) {
        let Some(data) = snapshot.data.as_deref() else {
            if self.loaded {
                self.loaded = false;
                let update = self.timeline.load(Vec::new(), ChatContext::default());
                self.apply(&update, change);
            }
            self.set_client(client, snapshot, change);
            return;
        };
        let first = !self.loaded || changes.reset;
        if first || changes.thread {
            (self.settings.workspace_root, self.settings.windows_host) =
                source::workspace(client, &snapshot.key, &data.thread);
            self.set_settings(change);
        }
        if first {
            self.loaded = true;
            self.load(data, snapshot, change);
        } else {
            if changes.timeline && !self.moved(data, change) {
                self.load(data, snapshot, change);
            }
            for id in &changes.items {
                self.upsert(data, id, change);
            }
            if self.seen.differs(data, snapshot.has_more_history) {
                let seen = &mut self.seen;
                let update = self.timeline.change_context(|context| {
                    seen.update(context, data, snapshot.has_more_history)
                });
                self.apply(&update, change);
            }
            self.add_text(data, changes, change);
        }
        self.follow_runs(data, change);
        self.set_client(client, snapshot, change);
    }

    fn add_text(&mut self, data: &ChatData, changes: &ChatChanges, change: &mut ListChange) {
        for added in &changes.appended {
            if let TextTarget::Item(id) = &added.target {
                self.append(data, id, added.range.start, change);
            }
        }
    }

    fn load(&mut self, data: &ChatData, snapshot: &ChatSnapshot, change: &mut ListChange) {
        self.lengths.clear();
        let mut context = ChatContext::default();
        self.seen = Seen::default();
        self.seen
            .update(&mut context, data, snapshot.has_more_history);
        let update = self.timeline.load(source::items(data), context);
        self.apply(&update, change);
    }

    /// Adds the few items that came at the end. False when more than that happened to the order.
    fn moved(&mut self, data: &ChatData, change: &mut ListChange) -> bool {
        const FEW: usize = 32;
        let known = self.timeline.item_count();
        let new = data.rows.len().saturating_sub(known);
        if data.rows.len() < known || new > FEW {
            return false;
        }
        let (old, added) = data.rows.split_at(known);
        let at_the_end = added
            .iter()
            .all(|row| self.timeline.item(&row.item_id).is_none())
            && old
                .last()
                .is_none_or(|row| self.timeline.item(&row.item_id).is_some());
        if at_the_end {
            for row in added {
                self.upsert(data, &row.item_id, change);
            }
        }
        at_the_end
    }

    fn upsert(&mut self, data: &ChatData, id: &str, change: &mut ListChange) {
        let Some(item) = source::item(data, id) else {
            return;
        };
        // What was fetched of a running call is out of date once it has ended.
        self.fetched.remove(id);
        match source::text(&item.item) {
            Some(text) => self.lengths.insert(id.to_owned(), text.len()),
            None => self.lengths.remove(id),
        };
        let update = self.timeline.upsert_item(item);
        self.apply(&update, change);
    }

    fn append(&mut self, data: &ChatData, id: &str, from: usize, change: &mut ListChange) {
        let added = data
            .turn_items
            .get(id)
            .and_then(|item| source::text(item)?.get(from..));
        match (added, self.lengths.get_mut(id)) {
            (Some(added), Some(length)) if *length == from => {
                *length += added.len();
                let update = self.timeline.append_text(id, added);
                self.apply(&update, change);
            }
            _ => self.upsert(data, id, change),
        }
    }

    /// A turn that is stopped while it is watched stays open; a new one closes the one before.
    fn follow_runs(&mut self, data: &ChatData, change: &mut ListChange) {
        let runs = data
            .runs
            .values()
            .filter(|run| wire(&run.status) != "queued");
        let latest = runs.max_by_key(|run| run.ordinal);
        // A run that failed says by its error whether its workspace is why; one that was stopped
        // before the agent started can only have been stopped there.
        let can_go_local = self.chat.is_some() && restart::possible(data);
        if can_go_local != self.can_go_local {
            self.can_go_local = can_go_local;
            self.redraw(change, |kind| matches!(kind, RowKind::WorktreeSetup(_)));
        }
        let retry_run = latest
            .filter(|run| {
                run.workspace_preparation.is_some()
                    && match wire(&run.status).as_str() {
                        "failed" => data.turn_items.values().any(|item| {
                            matches!(&**item, Item::Error(error)
                                if error.run_id.as_ref() == Some(&run.id)
                                    && error.failure.code.as_deref()
                                        == Some("workspace_preparation_failed"))
                        }),
                        "interrupted" => run.started_at.is_none(),
                        _ => false,
                    }
            })
            .map(|run| run.id.as_str().to_owned());
        if retry_run != self.retry_run {
            self.retry_run = retry_run;
            self.redraw(change, |kind| match kind {
                RowKind::Event(event) => matches!(event.source.item, Item::RunInterruptResult(_)),
                RowKind::Work(work) => {
                    let mut items = work.entries.iter().map(|entry| &entry.source.item);
                    items.any(|item| matches!(item, Item::Error(_)))
                }
                _ => false,
            });
        }
        let latest = latest.map(|run| (run.id.as_str().to_owned(), wire(&run.status)));
        if latest == self.latest {
            return;
        }
        let before = std::mem::replace(&mut self.latest, latest);
        let (Some((before, status)), Some((latest, now))) = (before, &self.latest) else {
            return;
        };
        let changed = if before != *latest {
            self.view.expanded_run_ids.remove(&before)
        } else if now == "interrupted" && status != *now {
            self.view.expanded_run_ids.insert(before)
        } else {
            false
        };
        if changed {
            self.show(change);
        }
    }

    fn set_client(&mut self, client: &Client, snapshot: &ChatSnapshot, change: &mut ListChange) {
        let state = source::client_state(client, snapshot, self.setup.clone());
        if state != self.client {
            self.client = state.clone();
            let update = self.timeline.set_client(state);
            self.apply(&update, change);
        }
    }

    fn sample_state(&self) -> ChatState {
        let working = self.timeline.working();
        let (yours, waiting) = standing::waiting(
            &self.timeline,
            standing::Around {
                server: None,
                thread: "",
                server_of: &|_| None,
            },
        );
        ChatState {
            loaded: true,
            live: true,
            working: working.is_working,
            running_run: working.running_run_id.as_ref().map(shared),
            waiting,
            yours,
            last_said: overview::last_said(&self.timeline),
            ..ChatState::default()
        }
    }

    fn state(&self, client: &Client, snapshot: &ChatSnapshot) -> ChatState {
        let working = self.timeline.working();
        let data = snapshot.data.as_deref();
        let server = client.server(&snapshot.key.server);
        let server = server.as_deref();
        let thread = &*snapshot.key.thread;
        let turn = data.and_then(|data| rows::turn(data, self.latest.as_ref()));
        let (yours, waiting) = standing::waiting(
            &self.timeline,
            standing::Around {
                server,
                thread,
                server_of: &|environment| {
                    about::server_of(client, &snapshot.key.server, environment)
                },
            },
        );
        ChatState {
            last_said: overview::last_said(&self.timeline),
            needs: server.and_then(|server| standing::needs(server, thread)),
            stop: data.and_then(|data| {
                standing::stop(data, server, waiting.is_some() || yours.is_some())
            }),
            waiting,
            yours,
            rest: server.and_then(|server| standing::rest(server, thread, now())),
            queued: data.map_or(0.0, standing::queued),
            names: self.names.version,
            loaded: data.is_some(),
            live: snapshot.status == SyncStatus::Live,
            sent: (snapshot.pending.last()).map(|message| shared(&message.message_id)),
            clock_ahead: server.map_or(0.0, |server| number(server.clock_ahead)),
            deleted: snapshot.status == SyncStatus::Deleted,
            error: snapshot.error.as_ref().map(shared),
            has_earlier: snapshot.has_more_history,
            loading_earlier: snapshot.loading_history,
            earlier_error: snapshot.history_error.as_ref().map(shared),
            working: working.is_working,
            running_run: working.running_run_id.as_ref().map(shared),
            turn: turn.as_ref().map(|(turn, _)| *turn),
            turn_of: turn.map(|(_, of)| shared(of)),
            problem: data.and_then(about::problem),
            missing: data
                .zip(server)
                .and_then(|(data, server)| folder::missing(data, server)),
            origin: data.and_then(|data| about::origin(data, client, &snapshot.key.server)),
            starting: data.and_then(|data| begin::starting(data, server)),
        }
    }
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

fn only_text(changes: &ChatChanges) -> bool {
    let rest =
        changes.reset || changes.status || changes.thread || changes.activity || changes.timeline;
    !rest && changes.items.is_empty() && changes.messages.is_empty() && !changes.appended.is_empty()
}

/// What a feed and its listeners in the client share.
struct Shared {
    open: RefCell<Open>,
    rows: Rc<Listeners<ListChange>>,
    states: Rc<Listeners<ChatState>>,
}

impl Shared {
    fn hear(self: &Rc<Self>, client: &Client, changes: &ChatChanges) {
        // Text that comes in is by far the most frequent change, and says nothing about the rest.
        if only_text(changes) && self.open.borrow().loaded {
            let key = self.open.borrow().chat.clone();
            let snapshot = key.and_then(|key| client.chat(&key));
            if let Some(data) = snapshot.and_then(|snapshot| snapshot.data.clone()) {
                self.change(|open, change| open.add_text(&data, changes, change));
            }
            return;
        }
        self.follow(client, |open, snapshot| {
            open.hear(client, snapshot, changes)
        });
    }

    /// Takes over what the client has now, and tells what differs in the rows and in the state.
    fn follow(
        self: &Rc<Self>,
        client: &Client,
        take: impl FnOnce(&mut Open, &ChatSnapshot) -> ListChange,
    ) {
        let key = self.open.borrow().chat.clone();
        let Some(snapshot) = key.and_then(|key| client.chat(&key)) else {
            return;
        };
        let (change, state, new_icons) = {
            let mut open = self.open.borrow_mut();
            let change = take(&mut open, &snapshot);
            let server = client.server(&snapshot.key.server);
            open.names.follow(server.as_deref(), &snapshot);
            let state = open.state(client, &snapshot);
            let differs = state != open.state;
            if differs {
                open.state = state.clone();
            }
            let new_icons = server.is_some_and(|server| open.mcp_icons.follow(&server));
            (change, differs.then_some(state), new_icons)
        };
        self.post(&change);
        if let Some(state) = state {
            self.states.post(&state);
        }
        if new_icons {
            self.fetch_mcp_icons(snapshot.key.server.clone());
        }
    }

    fn fetch_mcp_icons(self: &Rc<Self>, server: ServerKey) {
        let weak = Rc::downgrade(self);
        drop(live::keep_running(async move {
            let asked = live::command(|client| {
                client.call::<methods::McpServerIcons>(server.clone(), &Empty {})
            });
            // Without them the rows keep the icons of their tools.
            let Ok(answer) = asked.await else { return };
            let Some(shared) = weak.upgrade() else { return };
            shared.change(|open, change| {
                if open.mcp_icons.take(answer.icons) {
                    open.redraw(change, mcp_icons::may_show);
                }
            });
        }));
    }

    fn post(&self, change: &ListChange) {
        if *change != ListChange::default() {
            self.rows.post(change);
        }
    }

    fn change(&self, how: impl FnOnce(&mut Open, &mut ListChange)) {
        let mut change = ListChange::default();
        how(&mut self.open.borrow_mut(), &mut change);
        self.post(&change);
    }
}

/// The conversation of one chat while a screen shows it.
#[class]
pub struct ChatFeed {
    shared: Rc<Shared>,
    /// Ends the subscriptions when the feed goes.
    _listening: Vec<Listening>,
}

#[class]
impl ChatFeed {
    /// Opens a chat of a server.
    pub fn new(server: String, thread: String) -> Result<ChatFeed, String> {
        let chat = ChatKey::new(ServerKey::new(server), thread);
        let shared = Self::shared(Some(chat.clone()))?;
        let weak = Rc::downgrade(&shared);
        let opened = live::open_chat(chat.clone(), move |client, changes| {
            if let Some(shared) = Weak::upgrade(&weak) {
                shared.hear(client, changes);
            }
        });
        let mut listening = vec![opened];
        listening.extend(watch_setup(&chat, &shared));
        // The client may have the chat already, from the last time or for another view.
        if let Some(client) = live::client() {
            let changes = ChatChanges {
                reset: true,
                ..ChatChanges::default()
            };
            shared.hear(&client, &changes);
        }
        Ok(ChatFeed {
            shared,
            _listening: listening,
        })
    }

    /// A chat from a server's record of it instead of a live one: for tests and pictures.
    pub fn sample(json: String) -> Result<ChatFeed, String> {
        let projection: OrchestrationV2ThreadProjection =
            serde_json::from_str(&json).map_err(|error| error.to_string())?;
        let shared = Self::shared(None)?;
        shared.change(|open, change| {
            let update = open.timeline.load_projection(&projection);
            open.apply(&update, change);
            open.loaded = true;
            open.state = open.sample_state();
        });
        Ok(ChatFeed {
            shared,
            _listening: Vec::new(),
        })
    }

    fn shared(chat: Option<ChatKey>) -> Result<Rc<Shared>, String> {
        Ok(Rc::new(Shared {
            open: RefCell::new(Open::new(chat)?),
            rows: Listeners::new(),
            states: Listeners::new(),
        }))
    }

    /// Every key, in order.
    pub fn keys(&self) -> Vec<SharedString> {
        let open = self.shared.open.borrow();
        open.timeline
            .rows()
            .iter()
            .map(|row| shared(&row.key))
            .collect()
    }

    /// The row under a key.
    pub fn row(&self, key: String) -> Option<ChatRow> {
        self.shared.open.borrow().row(&key)
    }

    /// Hears how the rows change.
    pub fn on_change(&self, #[args(change)] listener: Callback<ListChange>) -> Stop {
        self.shared.rows.add(listener)
    }

    /// The state besides the rows.
    pub fn state(&self) -> ChatState {
        self.shared.open.borrow().state.clone()
    }

    /// Hears every later state.
    pub fn on_state(&self, #[args(state)] listener: Callback<ChatState>) -> Stop {
        self.shared.states.add(listener)
    }

    /// How times are written and which tool calls show.
    pub fn configure(&self, clock: ChatClock, tool_calls: ChatToolCalls) {
        self.shared.change(|open, change| {
            open.settings.timestamp_format = match clock {
                ChatClock::System => TimestampFormat::Locale,
                ChatClock::TwelveHours => TimestampFormat::TwelveHour,
                ChatClock::TwentyFourHours => TimestampFormat::TwentyFourHour,
            };
            open.settings.tool_call_visibility = match tool_calls {
                ChatToolCalls::ShowAll => ToolCallVisibility::ShowAll,
                ChatToolCalls::HideSuccessful => ToolCallVisibility::HideSuccessful,
                ChatToolCalls::HideAll => ToolCallVisibility::HideAll,
                ChatToolCalls::Zen => ToolCallVisibility::Zen,
            };
            open.set_settings(change);
        });
    }

    /// Opens or closes a turn, an attempt, a group or a line of work.
    pub fn toggle(&self, kind: ChatFoldKind, id: String) {
        self.shared.change(|open, change| {
            let set = match kind {
                ChatFoldKind::Turn => &mut open.view.expanded_run_ids,
                ChatFoldKind::Attempt => &mut open.view.expanded_attempt_ids,
                ChatFoldKind::Group => &mut open.view.expanded_group_ids,
                ChatFoldKind::Line => {
                    if !open.opened.remove(&id) {
                        open.opened.insert(id.clone());
                    } else if matches!(open.fetched.get(&id), Some(Fetched::Failed(_))) {
                        // Opened again it is asked for again.
                        open.fetched.remove(&id);
                    }
                    change.changed.extend(open.row_of_line(&id));
                    return;
                }
            };
            if !set.remove(&id) {
                set.insert(id);
            }
            open.show(change);
        });
    }

    /// Opens what hides an item and gives the key of its row.
    pub fn reveal(&self, item: String) -> Option<SharedString> {
        self.shared.change(|open, change| {
            // An attempt can be inside a turn.
            while let Some(fold) = open.timeline.fold_containing(&item) {
                let new = match fold {
                    FoldRef::Turn(id) => open.view.expanded_run_ids.insert(id.to_string()),
                    FoldRef::Attempt(id) => open.view.expanded_attempt_ids.insert(id.to_string()),
                };
                if !new {
                    break;
                }
                open.show(change);
            }
            let shown = |open: &Open| {
                let mut rows = open.timeline.rows().iter();
                rows.any(|row| rows::shows(&row.kind, &item))
            };
            // Final answers only: this one is asked for all the same.
            if !shown(open) && open.view.revealed_message_id.as_ref() != Some(&item) {
                open.view.revealed_message_id = Some(item.clone());
                open.show(change);
            }
            // The words of a question stand in the details of its line.
            let asked = open.timeline.item(&item);
            if asked.is_some_and(|asked| matches!(asked.item, Item::UserInputRequest(_)))
                && open.opened.insert(item.clone())
            {
                change.changed.extend(open.row_of_line(&item));
            }
        });
        let open = self.shared.open.borrow();
        let row = open
            .timeline
            .rows()
            .iter()
            .find(|row| rows::shows(&row.kind, &item));
        row.map(|row| shared(&row.key))
    }

    /// Asks for what the server left out of a line, if anything. Its row changes when it is here.
    pub async fn fetch(this: Instance<Self>, line: String) {
        let Some(held) = this.with(|feed| feed.start_fetch(&line)) else {
            return;
        };
        let (shared, chat, thread) = held;
        let input = serde_json::json!({ "threadId": thread, "itemId": line });
        let result = match serde_json::from_value::<OrchestrationV2GetTurnItemInput>(input) {
            Ok(input) => {
                live::command(|client| {
                    client.call::<methods::GetTurnItem>(chat.server.clone(), &input)
                })
                .await
            }
            Err(error) => Err(error.to_string()),
        };
        shared.change(|open, change| {
            let fetched = match result {
                Ok(answer) => answer
                    .item
                    .map_or(Fetched::Gone, |item| Fetched::Whole(Arc::new(item))),
                Err(error) => Fetched::Failed(error),
            };
            open.fetched.insert(line.clone(), fetched);
            change.changed.extend(open.row_of_line(&line));
        });
    }

    fn start_fetch(&self, line: &str) -> Option<(Rc<Shared>, ChatKey, String)> {
        let mut open = self.shared.open.borrow_mut();
        let chat = open.chat.clone()?;
        let source = open.timeline.item(line)?;
        if !detail::left_out(&source.item)
            || matches!(
                open.fetched.get(line),
                Some(Fetched::Loading | Fetched::Whole(_))
            )
        {
            return None;
        }
        let thread = source.source_thread_id.as_str().to_owned();
        open.fetched.insert(line.to_owned(), Fetched::Loading);
        Some((Rc::clone(&self.shared), chat, thread))
    }

    /// Where a picture or file is loaded from, for a while. `at` is the attachment, the path, or
    /// the call whose output it is part of.
    pub async fn asset(
        this: Instance<Self>,
        kind: ChatAssetKind,
        at: String,
        index: Option<f64>,
    ) -> Result<ChatAddress, String> {
        let (chat, resource) = this.with(|feed| feed.resource(kind, at, index))?;
        let address =
            live::command(|client| client.asset_address(chat.server.clone(), resource)).await?;
        let expires = address.expires_at.duration_since(std::time::UNIX_EPOCH);
        Ok(ChatAddress {
            url: address.url,
            expires_at: expires.map_or(0.0, |at| at.as_secs_f64() * 1000.0),
        })
    }

    /// Saves a picture or file at a path the user chose.
    pub async fn save_asset(
        this: Instance<Self>,
        kind: ChatAssetKind,
        at: String,
        index: Option<f64>,
        to: String,
    ) -> Result<(), String> {
        let (chat, resource) = this.with(|feed| feed.resource(kind, at, index))?;
        media::save(&chat, resource, to.into()).await
    }

    /// A picture as a `data:` address, to copy it.
    pub async fn picture(
        this: Instance<Self>,
        kind: ChatAssetKind,
        at: String,
        index: Option<f64>,
    ) -> Result<String, String> {
        let (chat, resource) = this.with(|feed| feed.resource(kind, at, index))?;
        media::data_url(&chat, resource).await
    }

    /// Attaches a picture or file to the message that is written in this chat.
    pub async fn attach(
        this: Instance<Self>,
        kind: ChatAssetKind,
        at: String,
        index: Option<f64>,
        name: String,
    ) -> Result<(), String> {
        let (chat, resource) = this.with(|feed| feed.resource(kind, at, index))?;
        media::attach(&chat, resource, &name).await
    }

    /// Saves something the app loaded itself.
    pub async fn save_bytes(bytes: Vec<u8>, to: String) -> Result<(), String> {
        std::fs::write(&to, bytes).map_err(|error| error.to_string())
    }

    /// A picture the app loaded itself as a `data:` address, to copy it.
    pub fn picture_of(bytes: Vec<u8>) -> Result<String, String> {
        media::data_url_of(&bytes)
    }

    /// Attaches something the app loaded itself to the message that is written in this chat.
    pub async fn attach_bytes(
        this: Instance<Self>,
        bytes: Vec<u8>,
        name: String,
    ) -> Result<(), String> {
        let chat = this.with(ChatFeed::command)?.0;
        media::attach_bytes(&chat, &bytes, &name)
    }

    /// Writes a plan to a file: one of this computer, or one of the chat's folder, by its path in
    /// it. Gives the path the file has.
    pub async fn save_text(
        this: Instance<Self>,
        item: String,
        to: String,
        in_folder: bool,
    ) -> Result<String, String> {
        let text = this
            .with(|feed| feed.text(item))
            .ok_or("The plan is gone.")?;
        let text = format!("{}\n", text.trim_end());
        if !in_folder {
            std::fs::write(&to, text).map_err(|error| error.to_string())?;
            return Ok(to);
        }
        let chat = this.with(ChatFeed::command)?.0;
        let folder = live::client().and_then(|client| {
            let snapshot = client.chat(&chat)?;
            source::workspace(&client, &chat, &snapshot.data.as_ref()?.thread).0
        });
        let input = ProjectWriteFileInput {
            cwd: folder.ok_or("This thread does not have a workspace path to save into.")?,
            relative_path: to,
            contents: text,
            if_revisions: None,
        };
        let saved = live::command(|client| {
            client.call::<methods::ProjectsWriteFile>(chat.server.clone(), &input)
        })
        .await?;
        Ok(saved.relative_path)
    }

    fn resource(
        &self,
        kind: ChatAssetKind,
        at: String,
        index: Option<f64>,
    ) -> Result<(ChatKey, AssetResource), String> {
        let open = self.shared.open.borrow();
        let chat = open.chat.clone().ok_or("Not connected to a server.")?;
        let thread = &*chat.thread;
        let resource = match kind {
            ChatAssetKind::Attachment => {
                // Without this a page the agent made is a download.
                serde_json::json!({ "_tag": "attachment", "attachmentId": at, "disposition": "inline" })
            }
            ChatAssetKind::File => {
                serde_json::json!({ "_tag": "media-file", "threadId": thread, "path": at })
            }
            ChatAssetKind::Output => {
                // Rows of a forked chat belong to the chat they came from.
                let source = open.timeline.item(&at);
                let thread = source.map_or(thread, |source| source.source_thread_id.as_str());
                #[expect(
                    clippy::cast_sign_loss,
                    clippy::cast_possible_truncation,
                    reason = "a small index"
                )]
                let index = index.unwrap_or_default().max(0.0) as u64;
                serde_json::json!({ "_tag": "tool-output-image", "threadId": thread, "itemId": at, "index": index })
            }
        };
        let resource = serde_json::from_value(resource).map_err(|error| error.to_string())?;
        Ok((chat, resource))
    }

    /// Loads older turns.
    pub fn load_earlier(&self) {
        self.load(History::Page);
    }

    /// Loads all turns back to the one of an item, or all there are.
    pub fn load_back_to(&self, item: Option<String>) {
        self.load(item.map_or(History::Start, History::Entry));
    }

    /// Tries again to read the chat.
    pub fn reload(&self) {
        let chat = self.shared.open.borrow().chat.clone();
        if let (Some(client), Some(chat)) = (live::client(), chat) {
            client.retry(chat.server.clone());
            client.open_chat(chat);
        }
    }

    /// A text as the text view reads it: its files and contexts, and the skills and models it
    /// names, are marked for chips, its alerts have titles. Null when there is nothing to change.
    pub fn marked(&self, text: String) -> Option<String> {
        links::marked(&text, self.shared.open.borrow().names.all())
    }

    /// What was selected in a text, with its lists, links and bold. `near`: where it begins in a
    /// copy of the whole text. Null for code and for words the text does not have.
    pub fn copied(
        &self,
        text: String,
        selected: String,
        near: Option<f64>,
        math: bool,
    ) -> Option<ChatCopied> {
        let open = self.shared.open.borrow();
        copies::copied(&text, open.names.all(), math, &selected, near)
    }

    /// The link that quotes what was selected in the text of a message.
    pub fn cite(
        &self,
        message: String,
        text: String,
        selected: String,
        near: Option<f64>,
    ) -> Option<String> {
        let (chat, server) = self.snapshots()?;
        let open = self.shared.open.borrow();
        let text = (&*text, open.names.all());
        copies::quoted((&chat, &server), &message, text, &selected, near)
    }

    /// What a message carries that replies to an answer.
    pub fn reply(&self, message: String) -> Option<ChatReply> {
        let (chat, server) = self.snapshots()?;
        let open = self.shared.open.borrow();
        let entry = open.timeline.entry(&message)?;
        let ids = (&*message, entry.source_item_id.as_str());
        let text = (source::text(&entry.item)?, open.names.all());
        copies::reply((&chat, &server), ids, text)
    }

    /// What the address of a quote names.
    pub fn quote(&self, address: String) -> Option<ChatQuote> {
        let chat = self.shared.open.borrow().chat.clone();
        let server_of = |environment: &str| {
            let client = live::client()?;
            about::server_of(&client, &chat.as_ref()?.server, environment)
        };
        quotes::from_address(&address, &server_of)
    }

    /// The chat that a link names, or null for another link.
    pub fn linked_chat(&self, address: String) -> Option<ChatLinked> {
        let (environment, thread) = links::thread(&address)?;
        let chat = self.shared.open.borrow().chat.clone();
        let server = environment.and_then(|environment| {
            let client = live::client()?;
            about::server_of(&client, &chat.as_ref()?.server, &environment)
        });
        Some(ChatLinked {
            server,
            thread: shared(thread),
        })
    }

    /// Starts the sign-in to an MCP server that a conversation waits for. Gives the page to approve
    /// it on, or null when it is done already.
    pub async fn sign_in(
        this: Instance<Self>,
        name: String,
        place: String,
    ) -> Result<Option<String>, String> {
        let chat = this.with(ChatFeed::command)?.0;
        sign_in::start(chat, &name, &place).await
    }

    /// Ends it with the address the browser went to after the approval.
    pub async fn finish_sign_in(
        this: Instance<Self>,
        name: String,
        place: String,
        address: String,
    ) -> Result<(), String> {
        let chat = this.with(ChatFeed::command)?.0;
        sign_in::finish(chat, &name, &place, address).await
    }

    /// What can be done instead.
    pub fn without_sign_in(&self, name: String) -> ChatWithoutSignIn {
        let chat = self.shared.open.borrow().chat.clone();
        chat.map_or(ChatWithoutSignIn::Nothing, |chat| {
            sign_in::without(&chat, &name)
        })
    }

    /// Does that.
    pub async fn skip_sign_in(this: Instance<Self>, name: String) -> Result<(), String> {
        let chat = this.with(ChatFeed::command)?.0;
        sign_in::skip(chat, &name).await
    }

    /// The number of the newest turn that changed a file.
    pub fn turn_of(&self, path: String) -> Option<f64> {
        let chat = self.shared.open.borrow().chat.clone()?;
        let snapshot = live::client()?.chat(&chat)?;
        let path = path.replace('\\', "/");
        let is_it = |changed: &str| {
            let before = path.strip_suffix(changed);
            before.is_some_and(|before| before.is_empty() || before.ends_with('/'))
        };
        let checkpoints = snapshot.data.as_deref()?.checkpoints.values();
        let changing = checkpoints.filter(|one| one.files.iter().any(|file| is_it(&file.path)));
        #[expect(clippy::cast_precision_loss, reason = "a small number")]
        let turn = |ordinal: u64| ordinal as f64;
        changing
            .filter_map(|one| one.app_run_ordinal)
            .max()
            .map(turn)
    }

    /// An installed skill.
    pub fn skill(&self, name: String) -> Option<ChatNamed> {
        self.shared.open.borrow().names.skill(&name)
    }

    /// A model by its account and its id, `codex/gpt-6`.
    pub fn model(&self, mention: String) -> Option<ChatNamed> {
        self.shared.open.borrow().names.model(&mention)
    }

    /// The whole text of a message or a plan.
    pub fn text(&self, item: String) -> Option<SharedString> {
        let open = self.shared.open.borrow();
        match &open.timeline.entry(&item)?.item {
            Item::UserMessage(prompt) => Some(shared(&prompt.text)),
            item => source::text(item).map(shared),
        }
    }

    /// The models the next message hands the chat over from and to, when it is sent with this one.
    pub fn handoff_to(&self, instance: String, model: String) -> Option<ChatHandoff> {
        let chat = self.shared.open.borrow().chat.clone()?;
        let client = live::client()?;
        let snapshot = client.chat(&chat)?;
        let server = client.server(&chat.server)?;
        let (data, config) = (snapshot.data.as_deref()?, server.config.as_deref()?);
        pending_handoff(data, config, &instance, &model).map(Into::into)
    }

    /// The user's messages among the rows.
    pub fn marks(&self) -> Vec<ChatMark> {
        overview::marks(&self.shared.open.borrow().timeline)
    }

    /// Looks for a text in the whole chat: the match `step` after the one of an item, or the first
    /// one from a row on.
    pub async fn find(
        this: Instance<Self>,
        query: String,
        item: Option<String>,
        occurrence: f64,
        step: f64,
        row: Option<String>,
    ) -> Result<ChatHit, String> {
        let from_row = |row: String| {
            this.with(|feed| overview::message_from(&feed.shared.open.borrow().timeline, &row))
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let from = match item {
            Some(item) => Some((item, occurrence as u64)),
            None => row.and_then(from_row).map(|item| (item, 0)),
        };
        #[allow(clippy::cast_possible_truncation)]
        let step = step as i64;
        let chat = this.with(|feed| feed.shared.open.borrow().chat.clone());
        match chat {
            Some(chat) => overview::search(chat, &query, from.as_ref(), step).await,
            None => Ok(this.with(|feed| {
                let open = feed.shared.open.borrow();
                overview::search_messages(&open.timeline, &query, from.as_ref(), step)
            })),
        }
    }

    /// Ends the preparation of the chat's new worktree. Whether it was still going on.
    pub async fn cancel_setup(this: Instance<Self>) -> Result<bool, String> {
        let chat = this.with(ChatFeed::command)?.0;
        let input = serde_json::json!({ "threadId": &*chat.thread });
        let input: WorktreeSetupCancelInput =
            serde_json::from_value(input).map_err(|error| error.to_string())?;
        let done = live::command(|client| {
            client.call::<methods::WorktreeSetupCancel>(chat.server.clone(), &input)
        })
        .await?;
        Ok(done.cancelled)
    }

    /// Starts a new chat again in the project's own folder instead of its worktree. Gives the id
    /// of the chat that takes its place, or nothing when the worktree was ready meanwhile.
    pub async fn work_locally(this: Instance<Self>) -> Result<Option<String>, String> {
        let (chat, setup) = this.with(|feed| {
            let chat = feed.command()?.0;
            Ok::<_, String>((chat, feed.shared.open.borrow().setup.clone()))
        })?;
        let client = live::client().ok_or_else(|| "Not connected to a server.".to_owned())?;
        let snapshot = client.chat(&chat);
        let data = snapshot
            .and_then(|snapshot| snapshot.data.clone())
            .ok_or_else(|| "The chat is still loading.".to_owned())?;
        let running = setup.is_some_and(|setup| wire(&setup.phase) == "running");
        if running && !ChatFeed::cancel_setup(this).await? {
            return Ok(None);
        }
        // The message must arrive although the chat it came from is no longer on screen.
        let work = live::keep_running(async move { restart::in_project_folder(chat, &data).await });
        work.await.map(Some)
    }

    /// Whether a folder that was gone is there now.
    pub async fn finds_folder(this: Instance<Self>, path: String) -> Result<bool, String> {
        folder::is_there(this.with(ChatFeed::command)?.0, path).await
    }

    /// Gives the chat, or its project, another folder. Without a path it goes on in an empty one.
    pub async fn change_folder(
        this: Instance<Self>,
        path: Option<String>,
        of_project: bool,
    ) -> Result<(), String> {
        folder::change(this.with(ChatFeed::command)?.0, path, of_project).await
    }

    /// Stops the work in progress.
    pub async fn stop(this: Instance<Self>) -> Result<(), String> {
        this.with(ChatFeed::command)?
            .send(ThreadCommand::Interrupt { run: None })
            .await
    }

    /// Ends the processes of an agent that does not answer a stop. Says what came of it when that
    /// is not simply the end.
    pub async fn force_stop(this: Instance<Self>, run: String) -> Result<Option<String>, String> {
        let chat = this.with(ChatFeed::command)?.0;
        let input = serde_json::json!({ "threadId": &*chat.thread, "runId": run });
        let input: OrchestrationV2ForceStopThreadInput =
            serde_json::from_value(input).map_err(|error| error.to_string())?;
        let done = live::command(|client| {
            client.call::<methods::ForceStopThread>(chat.server.clone(), &input)
        })
        .await?;
        Ok(match done.outcome {
            Outcome::Killed | Outcome::Released => None,
            Outcome::Releasing => Some("The agent is still shutting down.".to_owned()),
            Outcome::Shared => Some(match done.shared_with_thread_ids.len() {
                0 => "The agent process kept running. It is shared with other working threads. Stop those to free it.".to_owned(),
                1 => "The agent process kept running. It is shared with 1 working thread. Stop that thread to free it.".to_owned(),
                count => format!("The agent process kept running. It is shared with {count} working threads. Stop those to free it."),
            }),
        })
    }

    /// Ends the rest of the chat: wakes it, takes it back from the settled ones, or notes that
    /// the user saw it wake.
    pub async fn resume(this: Instance<Self>) -> Result<(), String> {
        let commands = this.with(ChatFeed::command)?;
        // A snooze may have ended since the chat changed last.
        let server = live::client().and_then(|client| client.server(&commands.0.server));
        let rest = server.and_then(|server| standing::rest(&server, &commands.0.thread, now()));
        let command = match rest.map(|rest| rest.kind) {
            None => return Ok(()),
            Some(ChatRestKind::Snoozed) => ThreadCommand::Unsnooze,
            Some(ChatRestKind::Settled) => ThreadCommand::Unsettle {
                restore_unsettled_at: None,
            },
            Some(ChatRestKind::Woke) => ThreadCommand::Visit {
                visited_at: serde_json::from_value(serde_json::json!(
                    jiff::Timestamp::now().to_string()
                ))
                .map_err(|error| error.to_string())?,
                opened: true,
            },
        };
        commands.send(command).await
    }

    /// Prepares the worktree of a run again.
    pub async fn retry(this: Instance<Self>, run: String) -> Result<(), String> {
        let command = ThreadCommand::RetryWorkspace {
            run: run.as_str().into(),
        };
        this.with(ChatFeed::command)?.send(command).await
    }

    /// What going back to a message's `rewindTo` can bring back on disk.
    pub fn rewinds_files(&self, turn: f64) -> Option<ChatRewindFiles> {
        let open = self.shared.open.borrow();
        rewind::files(&open.timeline, turn)
    }

    /// Goes back to before a message, whose files are in the composer again. `turn` is its
    /// `rewindTo`.
    pub async fn rewind(
        this: Instance<Self>,
        message: String,
        turn: f64,
        restore_files: bool,
    ) -> Result<ChatTakenBack, String> {
        let chat = this.with(ChatFeed::command)?.0;
        let rewind = this
            .with(|feed| Rewind::new(chat, &feed.shared.open.borrow().timeline, turn, &message));
        let rewind = rewind.ok_or("The thread has changed. Select a message to rewind again.")?;
        live::keep_running(rewind.run(restore_files)).await
    }

    /// Makes a new chat that goes on after a turn, or after the newest one, and gives its id. An
    /// `aside` stays beside this one.
    pub async fn fork(
        this: Instance<Self>,
        run: Option<String>,
        aside: bool,
        from: Option<String>,
    ) -> Result<String, String> {
        let chat = this.with(ChatFeed::command)?.0;
        let target = vanish_client::new_id();
        let point = run.map_or_else(
            || serde_json::json!({ "type": "latest_stable" }),
            |run| serde_json::json!({ "type": "run", "runId": run }),
        );
        let mut command = serde_json::json!({
            "type": "thread.fork",
            "commandId": &*vanish_client::new_id(),
            "createdBy": "user",
            "creationSource": "web",
            "sourceThreadId": from.as_deref().unwrap_or(&chat.thread),
            "targetThreadId": &*target,
            "sourcePoint": point,
        });
        if aside {
            command["sideChat"] = true.into();
            command["title"] = "Side chat".into();
        }
        let command: OrchestrationV2Command =
            serde_json::from_value(command).map_err(|error| error.to_string())?;
        live::command(|client| {
            client.call::<methods::DispatchCommand>(chat.server.clone(), &command)
        })
        .await?;
        Ok(target.to_string())
    }

    fn load(&self, until: History) {
        let chat = self.shared.open.borrow().chat.clone();
        if let (Some(client), Some(chat)) = (live::client(), chat) {
            client.load_earlier(chat, until);
        }
    }

    fn snapshots(&self) -> Option<(Arc<ChatSnapshot>, Arc<ServerSnapshot>)> {
        let chat = self.shared.open.borrow().chat.clone()?;
        let client = live::client()?;
        Some((client.chat(&chat)?, client.server(&chat.server)?))
    }

    fn command(&self) -> Result<Commands, String> {
        let chat = self.shared.open.borrow().chat.clone();
        chat.map(Commands)
            .ok_or_else(|| "Not connected to a server.".to_owned())
    }

    /// Text added to a streaming answer of a sample.
    pub fn append(&self, item: String, text: String) {
        self.shared.change(|open, change| {
            let update = open.timeline.append_text(&item, &text);
            open.apply(&update, change);
        });
    }

    /// An item of a sample added or replaced, as the protocol sends it.
    pub fn upsert(&self, json: String) -> Result<(), String> {
        let item = serde_json::from_str(&json).map_err(|error| error.to_string())?;
        self.shared.change(|open, change| {
            let update = open.timeline.upsert_item(item);
            open.apply(&update, change);
        });
        Ok(())
    }

    /// The worktree setup a sample shows, as the protocol sends it.
    pub fn setup(&self, json: String) -> Result<(), String> {
        let setup: WorktreeSetupSnapshot =
            serde_json::from_str(&json).map_err(|error| error.to_string())?;
        self.shared.change(|open, change| {
            open.client.worktree_setup = Some(Arc::new(setup));
            let update = open.timeline.set_client(open.client.clone());
            open.apply(&update, change);
        });
        Ok(())
    }
}

/// Sends commands of one chat.
struct Commands(ChatKey);

impl Commands {
    async fn send(self, command: ThreadCommand) -> Result<(), String> {
        live::command(|client| client.thread_command(self.0, command)).await?;
        Ok(())
    }
}

/// Follows the preparation of a chat's new worktree. A chat without one hears nothing.
fn watch_setup(chat: &ChatKey, shared: &Rc<Shared>) -> Option<Listening> {
    let client = live::client()?;
    let input = serde_json::json!({ "threadId": &*chat.thread, "includeProjectCheck": true });
    let input: WorktreeSetupSubscribeInput = serde_json::from_value(input).ok()?;
    let feed: Feed<Option<WorktreeSetupSnapshot>> =
        client.watch::<methods::SubscribeWorktreeSetup>(chat.server.clone(), &input);
    let feed = RefCell::new(feed);
    let weak = Rc::downgrade(shared);
    let chat = chat.clone();
    Some(live::listen(move |client, changes| {
        let mut feed = feed.borrow_mut();
        let Some(shared) = weak.upgrade() else { return };
        // A child chat that starts to wait for the user changes only the list of chats.
        let list = changes.servers.get(&chat.server);
        let config = list.is_some_and(|list| list.config);
        let mut touched =
            config || list.is_some_and(|list| !list.chats.is_empty() || list.chats_reset);
        if changes.feeds.contains(&feed.id) {
            while let Some(event) = feed.try_next() {
                if let FeedEvent::Value(setup) = event {
                    shared.open.borrow_mut().setup = setup.map(Arc::new);
                    touched = true;
                }
            }
        }
        if touched {
            shared.follow(client, |open, snapshot| {
                let mut change = ListChange::default();
                open.set_client(client, snapshot, &mut change);
                if config {
                    open.renamed(&mut change);
                }
                change
            });
        }
    }))
}
