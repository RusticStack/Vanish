//! What one composer reads: its server's and chat's snapshots, and what the user chose and did
//! that no server knows yet. Only the latter stays when nobody shows this composer.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use nsh_core::prelude::*;
use vanish_client::composer as logic;
use vanish_client::contracts::{ProviderInteractionMode, RuntimeMode};
use vanish_client::{
    ChatChanges, ChatKey, ChatSnapshot, Client, Id, Phase, ServerKey, ServerSnapshot, SyncStatus,
};

use super::attachments::Item;
use super::next_prompt::NextPrompt;
use super::part::Part;
use super::types::{
    ComposerAttachment, ComposerChoice, ComposerContextUse, ComposerGoal, ComposerMachine,
    ComposerModes, ComposerNotice, ComposerProvider, ComposerQueuedMessage, ComposerRequest,
    ComposerStatus, ComposerTurn,
};
pub use crate::live::keep_running;
use crate::live::{self, Kept, Listening};

/// A chat that is only passed by does not ask for its folder: an agent's program may have to start
/// to answer.
const STAYS_AFTER: Duration = Duration::from_millis(400);

/// A chat, or the new chat of a project.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    pub server: ServerKey,
    pub thread: Option<Id>,
    pub project: Option<Id>,
}

/// A choice that the server has not confirmed yet.
struct Wanted<T> {
    value: T,
    /// The server took it: from now on its word counts.
    taken: bool,
}

/// What the user chose; for a chat only until the server says the same.
struct Choices<T>(Option<Wanted<T>>);

impl<T> Default for Choices<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Clone + PartialEq> Choices<T> {
    pub fn choose(&mut self, value: T) {
        self.0 = Some(Wanted {
            value,
            taken: false,
        });
    }

    fn get(&self) -> Option<T> {
        self.0.as_ref().map(|wanted| wanted.value.clone())
    }

    fn drop_when(&mut self, done: impl Fn(&Wanted<T>) -> bool) {
        if self.0.as_ref().is_some_and(done) {
            self.0 = None;
        }
    }

    /// The server's word after a change of the chat.
    fn heard(&mut self, value: &T) {
        self.drop_when(|wanted| wanted.taken || wanted.value == *value);
    }

    fn finish(&mut self, value: &T, taken: bool) {
        if let Some(wanted) = &mut self.0
            && wanted.value == *value
        {
            wanted.taken = taken;
            if !taken {
                self.0 = None;
            }
        }
    }
}

/// What only this app knows about a composer.
#[derive(Default)]
pub struct Local {
    pub items: Vec<Item>,
    /// The files of messages on their way out.
    pub leaving: Vec<logic::Prepared>,
    pub answers: logic::AnswerBook,
    /// Notices and plans the user put away.
    pub dismissed: HashSet<String>,
    pub stop: Option<logic::StopPress>,
    selection: Choices<logic::Selection>,
    runtime_mode: Choices<RuntimeMode>,
    interaction_mode: Choices<ProviderInteractionMode>,
    /// Messages on their way into the queue.
    pub sent: Vec<Id>,
    pub pending: Option<logic::PendingSend>,
    /// Where the chat can go, by request.
    places: HashMap<Id, logic::HandoffReview>,
    asked_places: HashMap<Id, Kept<()>>,
    /// The notices as they stand, with what their actions do.
    pub notices: Vec<logic::Notice>,
    /// Child chats that wait for an approval, open while they do.
    children: Vec<Child>,
    /// Reads again when something changes by time alone.
    timer: Option<(i64, Kept<()>)>,
    /// The newest question for suggestions.
    pub asked: u64,
    pub next_prompt: NextPrompt,
    /// Screens that show this composer, and what is followed for them.
    screens: usize,
    listening: Vec<Listening>,
    /// Of a new chat: the model and mode of the chat it was started from.
    like: Option<(Option<logic::Selection>, ProviderInteractionMode)>,
    /// The worktree a new chat is to work in.
    worktree: Option<String>,
    /// The folder whose skills were asked for; none until the screen stays.
    folder: Option<logic::ShownFolder>,
    staying: Option<Kept<()>>,
}

impl Local {
    fn has_input(&self) -> bool {
        !self.items.is_empty()
            || !self.leaving.is_empty()
            || !self.answers.is_empty()
            || !self.dismissed.is_empty()
            || self.next_prompt.has_dismissal()
            || self.stop.is_some()
            || self.selection.0.is_some()
            || self.runtime_mode.0.is_some()
            || self.interaction_mode.0.is_some()
            || !self.sent.is_empty()
            || self.pending.is_some()
            || self.like.is_some()
            || self.worktree.is_some()
    }

    /// What is to be there after a restart.
    pub fn unsent(&self, files: Vec<logic::Prepared>) -> logic::Unsent {
        logic::Unsent {
            files,
            pending: self.pending.clone(),
            selection: self.selection.get(),
            runtime_mode: self.runtime_mode.get(),
            interaction_mode: self.interaction_mode.get(),
        }
    }

    /// Chooses what was chosen before the restart, except where the user chose since.
    pub fn choose_again(&mut self, unsent: &logic::Unsent) {
        fn again<T: Clone + PartialEq>(choices: &mut Choices<T>, before: Option<&T>) {
            if let (None, Some(before)) = (choices.get(), before) {
                choices.choose(before.clone());
            }
        }
        self.pending.clone_from(&unsent.pending);
        again(&mut self.selection, unsent.selection.as_ref());
        again(&mut self.runtime_mode, unsent.runtime_mode.as_ref());
        again(&mut self.interaction_mode, unsent.interaction_mode.as_ref());
    }
}

struct Child {
    thread: Id,
    title: String,
    open: Listening,
}

/// Each piece TSX hears about by itself.
#[derive(Default)]
pub struct Parts {
    pub status: Rc<Part<ComposerStatus>>,
    pub turn: Rc<Part<ComposerTurn>>,
    pub requests: Rc<Part<Vec<ComposerRequest>>>,
    pub queue: Rc<Part<Vec<ComposerQueuedMessage>>>,
    pub goal: Rc<Part<Option<ComposerGoal>>>,
    pub notices: Rc<Part<Vec<ComposerNotice>>>,
    pub context: Rc<Part<Option<ComposerContextUse>>>,
    pub compaction: Rc<Part<Option<f64>>>,
    pub providers: Rc<Part<Vec<ComposerProvider>>>,
    pub favorites: Rc<Part<Vec<String>>>,
    pub choice: Rc<Part<ComposerChoice>>,
    /// The accounts this chat can go on with.
    pub switchable: Rc<Part<Vec<String>>>,
    pub machines: Rc<Part<Vec<ComposerMachine>>>,
    pub attachments: Rc<Part<Vec<ComposerAttachment>>>,
    /// What the user may want to write next.
    pub next_prompt: Rc<Part<Option<String>>>,
    /// When the commands and skills of the folder were last found to be others.
    pub skills: Rc<Part<Option<String>>>,
}

pub struct Shared {
    pub target: Target,
    /// Another text of the chat than its next message: an answer, or a waiting message that is
    /// edited. Such a one has only its files.
    pub slot: Option<String>,
    pub local: RefCell<Local>,
    active: RefCell<Option<Rc<Parts>>>,
}

/// Which snapshots are to be read again.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stale {
    pub chat: bool,
    pub agent: bool,
    pub config: bool,
    pub connection: bool,
    pub machines: bool,
}

impl Stale {
    pub const ALL: Self = Self {
        chat: true,
        agent: true,
        config: true,
        connection: true,
        machines: true,
    };
    pub const CHAT: Self = Self {
        chat: true,
        agent: false,
        config: false,
        connection: false,
        machines: false,
    };
}

/// The target of a composer and its slot, see [`Shared::slot`].
type Place = (Target, Option<String>);

/// A send or upload can outlive the last screen. Until it finishes, opening the same
/// place must find the same composer.
enum Saved {
    InUse(Weak<Shared>),
    Unsent(Box<Local>),
}

thread_local! {
    static KEPT: RefCell<HashMap<Place, Saved>> = RefCell::default();
    /// The ids of new chats, read at the first question.
    static NEXT: RefCell<Option<logic::NextChats>> = const { RefCell::new(None) };
    static NEXT_WRITER: Rc<tokio::sync::Mutex<()>> = Rc::default();
    static NEXT_SAVING: Cell<bool> = const { Cell::new(false) };
}

fn next_chats<T>(ask: impl FnOnce(&mut logic::NextChats) -> T) -> T {
    NEXT.with_borrow_mut(|next| {
        ask(next.get_or_insert_with(|| {
            // Invented data leaves no files.
            let folder = live::client().and_then(|_| super::folder().ok());
            logic::NextChats::open(folder.map(|folder| folder.join("new-chats.json")))
        }))
    })
}

/// The id that the next new chat of a project gets.
pub fn next_chat(server: &ServerKey, project: Option<&Id>) -> Id {
    let known = live::client().and_then(|client| client.server(server));
    let id = next_chats(|next| {
        next.id(server, project, |id| {
            known
                .as_ref()
                .is_some_and(|server| server.chats.threads.contains_key(id))
        })
    });
    schedule_next();
    id
}

pub fn known_next(server: &ServerKey, project: Option<&Id>) -> Option<Id> {
    next_chats(|next| next.known(server, project))
}

fn schedule_next() {
    if !next_chats(|next| next.dirty()) || NEXT_SAVING.with(|saving| saving.replace(true)) {
        return;
    }
    keep_running(async {
        let _ = flush_next().await;
        NEXT_SAVING.set(false);
    });
}

/// Id lookups are synchronous and can renew an unrelated project while a write is
/// in flight. Rebase the move before publishing, never overwrite a newer id.
async fn change_next<T>(change: impl Fn(&mut logic::NextChats) -> T) -> Result<T, String> {
    let writer = NEXT_WRITER.with(Rc::clone);
    let _guard = writer.lock().await;
    loop {
        let mut proposed = next_chats(|current| current.clone());
        let before = proposed.revision();
        let result = change(&mut proposed);
        if proposed.dirty() {
            let write = proposed.write(&*super::client()?);
            proposed = super::told(write.await)?;
        }
        if next_chats(|current| {
            if current.revision() != before {
                return false;
            }
            *current = proposed;
            true
        }) {
            return Ok(result);
        }
    }
}

pub async fn flush_next() -> Result<(), String> {
    let result = change_next(|_| ()).await;
    super::new_chat_problem(result.as_ref().err().cloned());
    result
}

pub async fn hand_over_next(
    server: &ServerKey,
    from: Option<&Id>,
    to: Option<&Id>,
    observed: bool,
) -> Result<(Option<Id>, Option<Id>), String> {
    change_next(|next| next.hand_over(server, from, to, observed)).await
}

pub async fn retire_next(server: &ServerKey, project: &str) -> Result<(), String> {
    change_next(|next| next.retire(server, project)).await
}

pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

/// Hears a chat only for what the composer reads. Text that streams is not part of it.
fn concerns(client: &Client, chat: &ChatKey, changes: &ChatChanges) -> bool {
    if changes.reset || changes.thread || changes.activity || changes.status {
        return true;
    }
    if changes.items.is_empty() {
        return false;
    }
    client
        .chat(chat)
        .and_then(|chat| chat.data.clone())
        .is_some_and(|data| {
            let mut items = changes.items.iter();
            items.any(|item| logic::is_request(&data, item))
        })
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = KEPT.try_with(|kept| {
            let mut kept = kept.borrow_mut();
            let place = (self.target.clone(), self.slot.clone());
            let local = self.local.get_mut();
            if local.has_input() {
                kept.insert(place, Saved::Unsent(Box::new(std::mem::take(local))));
            } else {
                kept.remove(&place);
            }
        });
    }
}

/// A queued notification belongs to the screens that asked for it. Even if the
/// composer is still busy, a later visit has other parts.
struct Observer {
    shared: Weak<Shared>,
    parts: Weak<Parts>,
}

impl Observer {
    fn upgrade(&self) -> Option<Rc<Shared>> {
        let shared = self.shared.upgrade()?;
        let current = shared
            .active
            .borrow()
            .as_ref()
            .is_some_and(|parts| std::ptr::eq(Rc::as_ptr(parts), self.parts.as_ptr()));
        current.then_some(shared)
    }
}

impl Shared {
    /// The composer of a target, shared by every screen.
    pub fn of(target: Target) -> Rc<Self> {
        Self::at(target, None)
    }

    /// The files of another text of the target.
    pub fn at(target: Target, slot: Option<String>) -> Rc<Self> {
        let place = (target, slot);
        let (shared, first) = KEPT.with_borrow_mut(|kept| {
            if let Some(Saved::InUse(weak)) = kept.get(&place)
                && let Some(shared) = weak.upgrade()
            {
                return (shared, false);
            }
            let (local, first) = match kept.remove(&place) {
                Some(Saved::Unsent(local)) => (*local, false),
                _ => (Local::default(), true),
            };
            let shared = Rc::new(Self {
                target: place.0.clone(),
                slot: place.1.clone(),
                local: RefCell::new(local),
                active: RefCell::default(),
            });
            kept.insert(place, Saved::InUse(Rc::downgrade(&shared)));
            (shared, first)
        });
        if first {
            shared.take_kept();
        }
        shared
    }

    /// The places that may already have input when the saved drafts arrive.
    pub fn all() -> Vec<Rc<Self>> {
        let places = KEPT.with_borrow(|kept| kept.keys().cloned().collect::<Vec<_>>());
        places
            .into_iter()
            .map(|(target, slot)| Self::at(target, slot))
            .collect()
    }

    pub(super) fn visible(&self) -> Option<Rc<Parts>> {
        self.active.borrow().clone()
    }

    pub(super) fn parts(&self) -> Rc<Parts> {
        self.visible().unwrap_or_default()
    }

    fn observing(self: &Rc<Self>) -> Observer {
        Observer {
            shared: Rc::downgrade(self),
            parts: Rc::downgrade(&self.parts()),
        }
    }

    pub fn chat(&self) -> Option<ChatKey> {
        let thread = self.target.thread.clone()?;
        Some(ChatKey {
            server: self.target.server.clone(),
            thread,
        })
    }

    /// The chat this composer writes to, or will.
    pub fn chat_to_be(&self) -> ChatKey {
        self.chat().unwrap_or_else(|| ChatKey {
            server: self.target.server.clone(),
            thread: next_chat(&self.target.server, self.target.project.as_ref()),
        })
    }

    /// A screen shows this composer: from now on it follows its server and chat.
    pub fn enter(self: &Rc<Self>) {
        let first = {
            let mut local = self.local.borrow_mut();
            local.screens += 1;
            local.screens == 1
        };
        if first {
            self.active.replace(Some(Rc::default()));
            self.publish_attachments();
            let listening = self.follow();
            let staying = self.slot.is_none().then(|| self.stay());
            let mut local = self.local.borrow_mut();
            local.listening = listening;
            local.staying = staying;
        }
    }

    /// A screen went away. After the last one nothing is followed any more.
    pub fn leave(&self) {
        let mut local = self.local.borrow_mut();
        local.screens = local.screens.saturating_sub(1);
        if local.screens > 0 {
            return;
        }
        let listening = std::mem::take(&mut local.listening);
        let children = std::mem::take(&mut local.children);
        let timer = local.timer.take();
        let staying = local.staying.take();
        for (_, check) in local.asked_places.drain() {
            check.cancel();
        }
        local.places = HashMap::new();
        local.notices = Vec::new();
        local.asked = local.asked.wrapping_add(1);
        local.folder = None;
        local.next_prompt.stop();
        // Outside the borrow: closing a chat can call back.
        drop(local);
        self.active.take();
        if let Some((_, timer)) = timer {
            timer.cancel();
        }
        if let Some(staying) = staying {
            staying.cancel();
        }
        drop((listening, children));
    }

    fn stay(self: &Rc<Self>) -> Kept<()> {
        let weak = self.observing();
        keep_running(async move {
            timer(STAYS_AFTER).await;
            if let Some(shared) = weak.upgrade() {
                shared.local.borrow_mut().folder = Some(logic::ShownFolder::default());
                shared.show_folder();
            }
        })
    }

    /// The folder the agent works in.
    pub fn folder(&self, server: &ServerSnapshot) -> Option<String> {
        let worktree = match &self.target.thread {
            Some(thread) => server.chats.threads.get(thread)?.worktree_path.clone(),
            None => self.local.borrow().worktree.clone(),
        };
        worktree.or_else(|| {
            let project = server.chats.projects.get(&self.project(server)?)?;
            Some(project.workspace_root.clone())
        })
    }

    /// The new chat is to work in this worktree, or in the project's folder.
    pub fn work_in(&self, worktree: Option<String>) {
        if self.local.borrow().worktree != worktree {
            self.local.borrow_mut().worktree = worktree;
            self.show_folder();
        }
    }

    /// Asks for the commands and skills of the folder where that is needed, and tells of new ones.
    fn show_folder(&self) {
        let Some(parts) = self.visible() else { return };
        let Some(client) = live::client() else { return };
        let Some(server) = client.server(&self.target.server) else {
            return;
        };
        let place = self.selection().zip(self.folder(&server));
        let (selection, folder) = place.as_ref().map(|(one, other)| (one, &**other)).unzip();
        if let Some(shown) = &mut self.local.borrow_mut().folder {
            shown.show(&client, &server, selection, folder);
        }
        let read_at = server
            .config
            .as_deref()
            .and_then(|config| logic::folder_read_at(config, selection?, folder?));
        parts.skills.set(read_at);
    }

    fn follow(self: &Rc<Self>) -> Vec<Listening> {
        let weak = self.observing();
        if self.slot.is_some() {
            self.go_on_uploading();
            return vec![live::listen(move |_, changes| {
                if let Some(shared) = weak.upgrade()
                    && let Some(server) = changes.servers.get(&shared.target.server)
                    && server.connection
                {
                    shared.go_on_uploading();
                }
            })];
        }
        let mut all = vec![live::listen(move |client, changes| {
            let Some(shared) = weak.upgrade() else { return };
            let mut stale = Stale {
                machines: shared.target.thread.is_none()
                    && (changes.server_list
                        || changes
                            .servers
                            .values()
                            .any(|server| server.connection || server.projects)),
                ..Stale::default()
            };
            if let Some(server) = changes.servers.get(&shared.target.server) {
                stale.connection = server.connection;
                stale.agent = server.agent_sessions;
                stale.config = server.config || server.projects;
                let own = shared.target.thread.as_ref();
                let own_row = own.is_some_and(|own| server.chats.contains(own));
                stale.chat = own_row || server.chats_reset || server.list_status;
                if shared.children_changed(client, &server.chats, server.chats_reset) {
                    stale.chat = true;
                }
            }
            stale.chat |= shared.local.borrow_mut().next_prompt.hear(changes);
            shared.read(client, stale);
        })];
        if let Some(chat) = self.chat() {
            let weak = self.observing();
            let key = chat.clone();
            all.push(live::open_chat(chat, move |client, changes| {
                if let Some(shared) = weak.upgrade()
                    && concerns(client, &key, changes)
                {
                    shared.read(client, Stale::CHAT);
                }
            }));
        }
        if let Some(client) = live::client() {
            self.children_changed(&client, &[], true);
            self.read(&client, Stale::ALL);
        }
        all
    }

    /// Opens the child chats that ask for something and closes the others.
    fn children_changed<'a>(
        self: &Rc<Self>,
        client: &Client,
        changed: impl IntoIterator<Item = &'a Id>,
        all: bool,
    ) -> bool {
        let Some(own) = &self.target.thread else {
            return false;
        };
        let Some(server) = client.server(&self.target.server) else {
            return false;
        };
        let threads = &server.chats.threads;
        let mut changed = changed.into_iter();
        let touched = all
            || changed.any(|id| {
                threads.get(id).is_some_and(|thread| {
                    let parent = thread.lineage.parent_thread_id.as_ref();
                    parent.is_some_and(|parent| parent.as_str() == &**own)
                })
            });
        if !touched {
            return false;
        }
        let asking = logic::asking_children(own, threads);
        let mut old = std::mem::take(&mut self.local.borrow_mut().children);
        let same = old.len() == asking.len()
            && old
                .iter()
                .zip(&asking)
                .all(|(child, (thread, title))| child.thread == *thread && child.title == *title);
        if same {
            self.local.borrow_mut().children = old;
            return false;
        }
        let mut children = Vec::with_capacity(asking.len());
        for (thread, title) in asking {
            let open = match old.iter().position(|child| child.thread == thread) {
                Some(at) => old.swap_remove(at).open,
                None => self.open_child(ChatKey {
                    server: self.target.server.clone(),
                    thread: thread.clone(),
                }),
            };
            children.push(Child {
                thread,
                title,
                open,
            });
        }
        self.local.borrow_mut().children = children;
        true
    }

    fn open_child(self: &Rc<Self>, chat: ChatKey) -> Listening {
        let weak = self.observing();
        let key = chat.clone();
        live::open_chat(chat, move |client, changes| {
            if let Some(shared) = weak.upgrade()
                && concerns(client, &key, changes)
            {
                shared.read(client, Stale::CHAT);
            }
        })
    }

    /// Reads again after the user did something.
    pub fn reread(self: &Rc<Self>, stale: Stale) {
        if let Some(client) = live::client() {
            self.read(&client, stale);
        }
    }

    pub fn read(self: &Rc<Self>, client: &Client, stale: Stale) {
        let Some(parts) = self.visible() else { return };
        let Some(server) = client.server(&self.target.server) else {
            return;
        };
        if stale.machines {
            let machines = if self.target.thread.is_none() {
                let project = self.target.project.as_ref();
                logic::machines(&client.servers(), &self.target.server, project)
            } else {
                Vec::new()
            };
            let machines = machines.into_iter().map(ComposerMachine::from).collect();
            parts.machines.set(machines);
        }
        if stale.connection && server.connection.phase == Phase::Connected {
            self.go_on_uploading();
        }
        let chat = self.chat().and_then(|chat| client.chat(&chat));
        let selection = self.selection();
        if stale.chat || stale.config {
            self.read_choice(&server, chat.as_deref());
            self.read_chat(client, &server, chat.as_deref());
            let data = chat.as_ref().and_then(|chat| chat.data.as_deref());
            self.read_next_prompt(client, &server, data);
        }
        // The chosen model is listed although it is hidden or gone.
        if stale.config || self.selection() != selection {
            self.read_models(&server);
        }
        if stale.chat || stale.config || stale.connection || stale.agent {
            parts.status.set(self.status(&server, chat.as_deref()));
        }
        if stale.chat || stale.config || stale.connection {
            self.show_folder();
        }
    }

    fn status(&self, server: &ServerSnapshot, chat: Option<&ChatSnapshot>) -> ComposerStatus {
        let data = chat.and_then(|chat| chat.data.as_deref());
        let blocked = if self.target.thread.is_some() {
            logic::blocked(chat.map_or(SyncStatus::Empty, |chat| chat.status), data)
        } else {
            let config = server.config.as_deref();
            let refused = self.target.project.is_none()
                && config.is_some_and(|config| config.scratch_workspace_root.is_none());
            refused.then(|| {
                "Choose a project first: this server starts no chats without one".to_owned()
            })
        };
        let connection = &server.connection;
        ComposerStatus {
            connected: connection.phase == Phase::Connected,
            agent: chat
                .and_then(|chat| vanish_client::sidebar::agent_line(server, chat))
                .map(Into::into),
            server: server.label.clone(),
            given_up: !matches!(
                connection.phase,
                Phase::Connected | Phase::Connecting | Phase::Reconnecting
            ),
            reason: connection
                .failure
                .as_ref()
                .map(|failure| failure.message.clone()),
            blocked,
            started: data.is_some_and(|data| !data.runs.is_empty()),
        }
    }

    /// The project's id: the chat's own, or the one of the new chat.
    pub fn project(&self, server: &ServerSnapshot) -> Option<Id> {
        match &self.target.thread {
            Some(thread) => {
                let thread = server.chats.threads.get(thread)?;
                Some(thread.project_id.as_str().into())
            }
            None => self.target.project.clone(),
        }
    }

    fn read_choice(&self, server: &ServerSnapshot, chat: Option<&ChatSnapshot>) {
        let mut local = self.local.borrow_mut();
        let config = server.config.as_deref();
        let project = self.project(server);
        let data = chat.and_then(|chat| chat.data.as_deref());
        // The list shows a change at once, the chat only when the server confirmed it.
        let row = self
            .target
            .thread
            .as_ref()
            .and_then(|thread| server.chats.threads.get(thread));
        let held = row
            .map(|row| logic::Selection::read(&row.model_selection))
            .or_else(|| data.map(|data| logic::Selection::read(&data.thread.model_selection)));
        if let Some(held) = &held {
            local.selection.heard(held);
        }
        if let Some(data) = data {
            local.runtime_mode.heard(&data.thread.runtime_mode);
            local.interaction_mode.heard(&data.thread.interaction_mode);
        }
        let selection = local.selection.get().or(held).or_else(|| {
            let project = project
                .as_ref()
                .and_then(|id| server.chats.projects.get(id));
            if self.target.thread.is_some() {
                return None;
            }
            let threads = &server.chats.threads;
            let like = local.like.as_ref().and_then(|(like, _)| like.as_ref());
            logic::default_selection(config?, project.map(AsRef::as_ref), threads, like)
        });
        let runtime_mode = local
            .runtime_mode
            .get()
            .or_else(|| data.map(|data| data.thread.runtime_mode))
            .or_else(|| {
                config.map(|config| logic::default_runtime_mode(config, project.as_deref()))
            })
            .unwrap_or(RuntimeMode::FullAccess);
        let interaction_mode = local
            .interaction_mode
            .get()
            .or_else(|| data.map(|data| data.thread.interaction_mode))
            .or_else(|| local.like.as_ref().map(|(_, mode)| *mode))
            .unwrap_or(ProviderInteractionMode::Default);
        let chosen = selection.as_ref();
        self.parts().choice.set(ComposerChoice {
            runtime_mode: logic::allowed_runtime_mode(config, chosen, runtime_mode).into(),
            interaction_mode: logic::allowed_interaction_mode(config, chosen, interaction_mode)
                .into(),
            selection: selection.map(Into::into),
        });
    }

    pub fn selection(&self) -> Option<logic::Selection> {
        self.parts().choice.now().selection.map(Into::into)
    }

    /// A new chat can open after its predecessor's last screen has closed.
    pub(super) fn inherited(&self) -> (Option<logic::Selection>, ProviderInteractionMode) {
        if let Some(parts) = self.active.borrow().as_ref() {
            let choice = parts.choice.now();
            return (
                choice.selection.map(Into::into),
                choice.interaction_mode.into(),
            );
        }
        let local = self.local.borrow();
        let server = live::client().and_then(|client| client.server(&self.target.server));
        let thread = server
            .as_ref()
            .and_then(|server| server.chats.threads.get(self.target.thread.as_ref()?));
        let selection = local
            .selection
            .get()
            .or_else(|| thread.map(|thread| logic::Selection::read(&thread.model_selection)));
        let mode = local
            .interaction_mode
            .get()
            .or_else(|| thread.map(|thread| thread.interaction_mode))
            .unwrap_or(ProviderInteractionMode::Default);
        (selection, mode)
    }

    fn read_models(&self, server: &ServerSnapshot) {
        let Some(config) = server.config.as_deref() else {
            return;
        };
        let project = self.project(server);
        let parts = self.parts();
        let selection = self.selection();
        let providers = logic::providers(config, project.as_deref(), selection.as_ref());
        parts
            .providers
            .set(providers.into_iter().map(Into::into).collect());
        parts.favorites.set(logic::favorites(config));
    }

    fn read_chat(
        self: &Rc<Self>,
        client: &Client,
        server: &ServerSnapshot,
        chat: Option<&ChatSnapshot>,
    ) {
        let at = now();
        let data = chat.and_then(|chat| chat.data.as_deref());
        let config = server.config.as_deref();
        let parts = self.parts();
        let selection = self.selection();
        let mut next: Vec<Option<i64>> = Vec::new();

        if let Some(chat) = chat {
            let mut local = self.local.borrow_mut();
            let choice = parts.choice.now();
            let modes = ComposerModes {
                runtime_mode: choice.runtime_mode,
                interaction_mode: choice.interaction_mode,
            };
            let modes = config
                .filter(|config| config.environment.capabilities.message_modes)
                .map(|_| modes.into());
            let (turn, later) = logic::turn(chat, modes, local.stop.as_ref(), at);
            if turn.phase == logic::TurnPhase::Idle {
                local.stop = None;
            }
            next.push(later);
            parts.turn.set(turn.into());
            let threads = Some(&*server.chats.threads);
            let queue = logic::queue(chat, threads, &local.sent);
            parts.queue.set(queue.into_iter().map(Into::into).collect());
        }
        if let Some(data) = data {
            parts.goal.set(logic::goal(data).map(Into::into));
            parts.context.set(
                logic::context_use(data).map(|context| {
                    ComposerContextUse::of(context, logic::tells_context_parts(data))
                }),
            );
            if let (Some(config), Some(selection)) = (config, &selection) {
                let offer = logic::compaction_offer(data, config, selection, at);
                next.push(offer.from);
                #[allow(clippy::cast_precision_loss)]
                parts
                    .compaction
                    .set(offer.tokens.map(|tokens| tokens as f64));
                let instances = config.providers.iter().map(|one| one.instance_id.as_str());
                let able = instances.filter(|one| logic::can_switch_to(data, config, one));
                parts.switchable.set(able.map(str::to_owned).collect());
            }
        } else if self.target.thread.is_none()
            && let Some(config) = config
        {
            let instances = config.providers.iter().map(|one| one.instance_id.as_str());
            parts.switchable.set(instances.map(str::to_owned).collect());
        }
        let (notices, later) = logic::notices(data, config, selection.as_ref(), &server.label, at);
        next.push(later);
        {
            let mut local = self.local.borrow_mut();
            let shown: Vec<logic::Notice> = notices
                .into_iter()
                .filter(|notice| !(notice.dismissible && local.dismissed.contains(&notice.id)))
                .collect();
            parts
                .notices
                .set(shown.iter().cloned().map(Into::into).collect());
            local.notices = shown;
        }
        if let Some(data) = data {
            self.read_requests(client, data);
        }
        self.wake_at(next.into_iter().flatten().filter(|later| *later > at).min());
    }

    fn read_requests(self: &Rc<Self>, client: &Client, data: &vanish_client::chat::ChatData) {
        let mut local = self.local.borrow_mut();
        let mut found = logic::requests(data, &local.places);
        let mut open: Vec<Arc<ChatSnapshot>> = Vec::new();
        for child in &local.children {
            let key = ChatKey {
                server: self.target.server.clone(),
                thread: child.thread.clone(),
            };
            if let Some(chat) = client.chat(&key) {
                if let Some(data) = chat.data.as_deref() {
                    found.extend(logic::child_requests(data, &child.title));
                }
                open.push(chat);
            }
        }
        if !local.answers.is_empty() {
            let children = open.iter().filter_map(|chat| chat.data.as_deref());
            let known: Vec<_> = std::iter::once(data).chain(children).collect();
            local
                .answers
                .settle(|request| known.iter().any(|data| logic::waits_for(data, request)));
        }
        found.retain(|request| {
            !local.answers.hides(&request.id) && !local.dismissed.contains(&*request.id)
        });
        let still_wanted = |id: &Id| {
            found
                .iter()
                .any(|request| request.id == *id && matches!(request.ask, logic::Ask::Handoff(_)))
        };
        local.places.retain(|id, _| still_wanted(id));
        for (_, check) in local.asked_places.extract_if(|id, _| !still_wanted(id)) {
            check.cancel();
        }
        let unknown: Vec<Id> = found
            .iter()
            .filter(|request| matches!(request.ask, logic::Ask::Handoff(None)))
            .map(|request| request.id.clone())
            .filter(|request| !local.asked_places.contains_key(request))
            .collect();
        drop(local);
        for request in unknown {
            self.ask_places(client, request);
        }
        let server = self.target.server.as_str();
        let shown = found
            .into_iter()
            .map(|one| ComposerRequest::new(server, one));
        self.parts().requests.set(shown.collect());
    }

    pub(super) fn refresh_handoff(self: &Rc<Self>, request: &str) {
        let mut local = self.local.borrow_mut();
        local.places.remove(request);
        if let Some(check) = local.asked_places.remove(request) {
            check.cancel();
        }
        drop(local);
        self.reread(Stale::CHAT);
    }

    /// Asks once where the chat could go on.
    fn ask_places(self: &Rc<Self>, client: &Client, request: Id) {
        let Some(chat) = self.chat() else { return };
        let answer = logic::handoff_options(client, chat);
        let weak = self.observing();
        let id = request.clone();
        let check = keep_running(async move {
            answer
                .show(None, |review| {
                    let Some(shared) = weak.upgrade() else { return };
                    let mut local = shared.local.borrow_mut();
                    if !review.checking {
                        local.asked_places.remove(&id);
                    }
                    local.places.insert(id.clone(), review);
                    drop(local);
                    shared.reread(Stale::CHAT);
                })
                .await;
        });
        self.local.borrow_mut().asked_places.insert(request, check);
    }

    fn wake_at(self: &Rc<Self>, at: Option<i64>) {
        let mut local = self.local.borrow_mut();
        // Nobody looks: the next screen reads everything again.
        let at = at.filter(|_| local.screens > 0);
        if local.timer.as_ref().map(|(held, _)| *held) == at {
            return;
        }
        if let Some((_, timer)) = local.timer.take() {
            timer.cancel();
        }
        let Some(at) = at else { return };
        let wait = u64::try_from(at - now()).unwrap_or_default();
        let weak = self.observing();
        let timer = keep_running(async move {
            timer(Duration::from_millis(wait)).await;
            if let Some(shared) = weak.upgrade() {
                let ended = shared.local.borrow_mut().timer.take();
                shared.reread(Stale::CHAT);
                drop(ended);
            }
        });
        local.timer = Some((at, timer));
    }

    pub fn choose_selection(&self, selection: logic::Selection) {
        self.local.borrow_mut().selection.choose(selection);
        self.keep();
    }

    pub fn choose_runtime_mode(&self, mode: RuntimeMode) {
        self.local.borrow_mut().runtime_mode.choose(mode);
        self.keep();
    }

    pub fn choose_interaction_mode(&self, mode: ProviderInteractionMode) {
        self.local.borrow_mut().interaction_mode.choose(mode);
        self.keep();
    }

    pub fn finish_selection(&self, selection: &logic::Selection, taken: bool) {
        self.local.borrow_mut().selection.finish(selection, taken);
    }

    pub fn finish_runtime_mode(&self, mode: RuntimeMode, taken: bool) {
        self.local.borrow_mut().runtime_mode.finish(&mode, taken);
    }

    pub fn finish_interaction_mode(&self, mode: ProviderInteractionMode, taken: bool) {
        self.local
            .borrow_mut()
            .interaction_mode
            .finish(&mode, taken);
    }

    /// What the user attached goes to another composer, and what they chose for a new chat too.
    /// What stands there by default is not a choice: the other one has its own.
    pub fn hand_over(self: &Rc<Self>, to: &Rc<Self>) -> Result<(), String> {
        if Rc::ptr_eq(self, to) {
            return Ok(());
        }
        self.can_move_files(to)?;
        let pending = self.local.borrow_mut().pending.take();
        let discarded = |target: &Target| {
            target
                .project
                .as_deref()
                .is_some_and(|project| project.starts_with("#discarded-"))
        };
        if self.target.server == to.target.server
            && ((self.target.thread.is_none() && to.target.thread.is_none())
                || discarded(&self.target)
                || discarded(&to.target))
            && to.local.borrow().pending.is_none()
        {
            to.local.borrow_mut().pending = pending;
        }
        if self.target.thread.is_none() && to.target.thread.is_none() {
            let (selection, runtime_mode, interaction_mode) = {
                let mut local = self.local.borrow_mut();
                (
                    std::mem::take(&mut local.selection),
                    std::mem::take(&mut local.runtime_mode),
                    std::mem::take(&mut local.interaction_mode),
                )
            };
            let mut other = to.local.borrow_mut();
            // An account of one server means nothing to another.
            other.selection = if self.target.server == to.target.server {
                selection
            } else {
                Choices::default()
            };
            other.like = if self.target.server == to.target.server {
                self.local.borrow().like.clone()
            } else {
                None
            };
            other.runtime_mode = runtime_mode;
            other.interaction_mode = interaction_mode;
            drop(other);
            self.reread(Stale::CHAT);
            to.reread(Stale::CHAT);
        }
        self.move_files(to);
        Ok(())
    }

    /// The next new chat starts with the defaults again.
    pub fn forget_choices(&self) {
        next_chats(|next| next.renew(&self.target.server, self.target.project.as_ref()));
        schedule_next();
        let mut local = self.local.borrow_mut();
        local.selection = Choices::default();
        local.runtime_mode = Choices::default();
        local.interaction_mode = Choices::default();
        drop(local);
        self.keep();
    }

    pub fn start_like(
        self: &Rc<Self>,
        selection: Option<logic::Selection>,
        mode: ProviderInteractionMode,
    ) {
        self.local.borrow_mut().like = Some((selection, mode));
        self.reread(Stale::CHAT);
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::{ComposerApproval, ComposerChat};
    use super::*;

    #[test]
    fn a_successful_draft_save_cannot_clear_the_other_writers_error() {
        use super::super::{current_problem, journal_problem, new_chat_problem};

        new_chat_problem(Some("new chat".into()));
        journal_problem(Some("attachments".into()));
        assert_eq!(current_problem().as_deref(), Some("attachments"));
        journal_problem(None);
        assert_eq!(current_problem().as_deref(), Some("new chat"));
        new_chat_problem(None);
        assert_eq!(current_problem(), None);
    }

    fn target(thread: &str) -> Target {
        Target {
            server: ServerKey::new("test"),
            thread: Some(thread.into()),
            project: None,
        }
    }

    #[test]
    fn closing_a_chat_releases_approval_patches_and_answer_slots() {
        let mut requests = Vec::new();
        for index in 0..1_000 {
            let thread = format!("thread-{index}");
            let chat = Shared::of(target(&thread));
            chat.enter();
            chat.parts().requests.set(vec![ComposerRequest {
                id: "request".into(),
                chat: ComposerChat {
                    server: "test".into(),
                    thread: thread.clone(),
                },
                from: None,
                problem: None,
                question: None,
                plan: None,
                secret: None,
                handoff: None,
                approval: Some(ComposerApproval {
                    title: "edit".into(),
                    app_name: None,
                    text: String::new(),
                    language: None,
                    marks: vec![],
                    patch: Some("+file\n".repeat(1024)),
                    reason: None,
                    why_asked: None,
                    options: vec![],
                    supports_feedback: false,
                }),
            }]);
            requests.push(Rc::downgrade(&chat.parts().requests));
            for slot in ["first", "second"] {
                let files = Shared::at(target(&thread), Some(slot.into()));
                files.enter();
                files.leave();
            }
            chat.leave();
        }
        let bytes = requests
            .iter()
            .filter_map(Weak::upgrade)
            .flat_map(|part| part.now())
            .filter_map(|r| r.approval?.patch)
            .map(|s| s.len())
            .sum::<usize>();
        let kept = KEPT.with_borrow(HashMap::len);
        let alive = requests
            .iter()
            .filter(|part| part.strong_count() > 0)
            .count();
        assert_eq!((kept, alive, bytes), (0, 0, 0));
    }

    #[test]
    fn only_the_last_reader_releases_the_view_and_its_replies() {
        let first = Shared::of(target("one"));
        first.enter();
        let observer = first.observing();
        let generation = Rc::downgrade(&first.parts());
        first
            .parts()
            .next_prompt
            .set(Some("from the previous answer".into()));
        let second = Shared::of(target("one"));
        second.enter();
        assert!(Rc::ptr_eq(&first, &second));
        first.leave();
        assert!(observer.upgrade().is_some());
        assert_eq!(
            second.parts().next_prompt.now().as_deref(),
            Some("from the previous answer")
        );
        second.leave();
        assert!(generation.upgrade().is_none());
        assert!(observer.upgrade().is_none());
        first.enter();
        assert!(observer.upgrade().is_none());
        assert!(first.parts().next_prompt.now().is_none());
        first.leave();
    }

    #[test]
    fn a_send_keeps_its_destination_while_nobody_looks_at_the_chat() {
        let chat = Shared::of(target("away"));
        chat.enter();
        let pending = serde_json::from_value(serde_json::json!({
            "id": "attempt", "text": "Remember me", "contexts": [], "files": [],
            "destinations": [{"thread":"away", "message":"first", "model":null}],
            "restored": true
        }))
        .unwrap();
        chat.local.borrow_mut().pending = Some(pending);
        chat.leave();
        drop(chat);

        let again = Shared::of(target("away"));
        let pending = again.local.borrow_mut().pending.take().unwrap();
        assert_eq!(pending.text, "Remember me");
        assert_eq!(pending.destinations[0].message, "first");
        drop(again);
        assert!(KEPT.with_borrow(HashMap::is_empty));
    }

    #[test]
    fn an_unconfirmed_choice_and_an_answer_stay_without_their_screen() {
        let chat = Shared::of(target("away"));
        chat.enter();
        let answer = || Some(serde_json::json!("accept"));
        let command = chat
            .local
            .borrow_mut()
            .answers
            .begin("request", answer())
            .unwrap();
        Shared::of(target("choice")).choose_interaction_mode(ProviderInteractionMode::Plan);
        chat.leave();
        let lost = Err::<(), _>(vanish_client::CommandError::ConnectionLost);
        chat.local
            .borrow_mut()
            .answers
            .finish("request", &command, &lost);
        let old = Rc::downgrade(&chat);
        drop(chat);
        assert!(old.upgrade().is_none());
        let again = Shared::of(target("away"));
        let choice = Shared::of(target("choice"));
        assert_eq!(choice.inherited().1, ProviderInteractionMode::Plan);
        again.enter();
        assert_eq!(
            again.local.borrow_mut().answers.begin("request", answer()),
            Some(command)
        );
        again.local.borrow_mut().answers.settle(|_| false);
        choice.finish_interaction_mode(ProviderInteractionMode::Plan, false);
        drop(choice);
        again.leave();
        drop(again);
        assert!(KEPT.with_borrow(HashMap::is_empty));
    }
}
