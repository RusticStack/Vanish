//! The message composer of one chat, or of a project's new chat: what it shows and what it does.
//! The rules are in `vanish_client::composer`; here they meet the connection and TSX.

mod attachments;
mod journal;
mod next_prompt;
mod part;
mod rich_text;
mod state;
mod types;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use nsh_core::JsonValue;
use nsh_core::prelude::*;
use vanish_client::composer as logic;
use vanish_client::{
    ChatKey, Client, CommandError, History, Id, ServerKey, ServerSnapshot, ThreadCommand, Workspace,
};

pub use self::attachments::{files_folder, give_back, has_room};
pub use self::types::ComposerHandoffAsk;

use self::attachments::folder;
use self::part::Part;
use self::state::{Shared, Stale, Target, keep_running, now};
use self::types::{
    ComposerAnswerFiles, ComposerApprovalDecision, ComposerAttachment, ComposerChat,
    ComposerChoice, ComposerContextPart, ComposerContextUse, ComposerFile, ComposerFileText,
    ComposerGoal, ComposerGoalAction, ComposerInteractionMode, ComposerMachine, ComposerMessage,
    ComposerModeLimit, ComposerModelSelection, ComposerMovedIds, ComposerNotice, ComposerPastedKey,
    ComposerPlace, ComposerProvider, ComposerQueuedEdit, ComposerQueuedMessage, ComposerRecovery,
    ComposerRequest, ComposerRestoredPrompt, ComposerRuntimeMode, ComposerStashed, ComposerStatus,
    ComposerSuggestion, ComposerSuggestionMarker, ComposerTurn, ComposerWorkspaceMode,
};
use crate::{live, machines};

const OFFLINE: &str = "Not connected to a server.";
const NO_CHAT: &str = "Send a first message, then try again.";
/// Files are searched when the user stops typing for this long.
const TYPING: Duration = Duration::from_millis(120);
/// Going back through what the user wrote loads this many pages of older messages at most.
const EARLIER_PAGES: usize = 8;
const EARLIER_WAITS: usize = 200;

thread_local! {
    static STASH: Rc<Part<Vec<ComposerStashed>>> = Rc::default();
    static JOURNAL_ERRORS: live::Listeners<Option<String>> = live::Listeners::default();
    static SAVE_ERRORS: RefCell<[Option<String>; 2]> = const { RefCell::new([None, None]) };
    /// The folder was read and cleaned once.
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

fn journal_problem(problem: Option<String>) {
    save_problem(0, problem);
}

fn new_chat_problem(problem: Option<String>) {
    save_problem(1, problem);
}

fn current_problem() -> Option<String> {
    SAVE_ERRORS.with_borrow(|errors| errors.iter().flatten().next().cloned())
}

fn save_problem(index: usize, problem: Option<String>) {
    let before = current_problem();
    SAVE_ERRORS.with_borrow_mut(|errors| errors[index] = problem);
    let remaining = current_problem();
    if before != remaining {
        JOURNAL_ERRORS.with(|listeners| listeners.post(&remaining));
    }
}

pub fn register(registry: &mut Registry) {
    registry
        .class::<Composer>()
        .class::<rich_text::ComposerText>()
        .class::<ComposerFiles>()
        .module::<NewChats>();
}

/// New chats before their first message.
#[module]
pub struct NewChats;

#[module]
impl NewChats {
    /// The id that the next new chat of a project gets. What is opened beside the unsent chat
    /// belongs to it.
    pub fn id(server: String, project: Option<String>) -> String {
        let project = project.map(|project| Id::from(project.as_str()));
        state::next_chat(&ServerKey::new(server), project.as_ref()).to_string()
    }

    /// What an existing draft owns, without making an id just to look.
    pub fn known(server: String, project: Option<String>) -> Option<String> {
        state::known_next(&ServerKey::new(server), project.map(Id::from).as_ref())
            .map(|id| id.to_string())
    }

    /// The ids to publish together, once the new association is durable.
    pub async fn hand_over(
        server: String,
        from: Option<String>,
        to: Option<String>,
        observed: bool,
    ) -> Result<ComposerMovedIds, String> {
        let (source, destination) = keep_running(async move {
            state::hand_over_next(
                &ServerKey::new(server),
                from.map(Id::from).as_ref(),
                to.map(Id::from).as_ref(),
                observed,
            )
            .await
        })
        .await?;
        Ok(ComposerMovedIds {
            source: source.map(|id| id.to_string()),
            destination: destination.map(|id| id.to_string()),
        })
    }

    /// Forget the temporary chat id once a discarded draft can no longer be restored.
    pub async fn retire(server: String, project: String) -> Result<(), String> {
        keep_running(async move { state::retire_next(&ServerKey::new(server), &project).await })
            .await
    }
}

/// The files of another text of a chat than its next message: of an answer, or of a waiting
/// message that is edited.
#[class]
pub struct ComposerFiles {
    shared: Rc<Shared>,
    shown: Cell<bool>,
}

impl Drop for ComposerFiles {
    fn drop(&mut self) {
        self.close();
    }
}

#[class]
impl ComposerFiles {
    /// `slot` names the text of the chat.
    pub fn new(server: String, thread: String, slot: String) -> Self {
        let target = Target {
            server: ServerKey::new(server),
            thread: Some(thread.as_str().into()),
            project: None,
        };
        let shared = Shared::at(target, Some(slot));
        shared.enter();
        Self {
            shared,
            shown: Cell::new(true),
        }
    }

    /// Nobody sees them any more. They stay for the next one.
    pub fn close(&self) {
        if self.shown.replace(false) {
            self.shared.leave();
        }
    }

    /// The files.
    pub fn attachments(&self) -> Vec<ComposerAttachment> {
        self.shared.parts().attachments.now()
    }

    /// Hears when they change.
    pub fn on_attachments(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().attachments.on_change(listener)
    }

    /// Attaches files, as `Composer.attach` does.
    pub async fn attach(
        this: Instance<Self>,
        files: Vec<ComposerFile>,
        resize: bool,
    ) -> Result<String, String> {
        let shared = this.with(|files| Rc::clone(&files.shared));
        keep_running(shared.attach(new_files(files), resize)).await
    }

    /// Removes a file.
    pub fn detach(&self, id: String) {
        self.shared.detach(&id);
    }

    /// Reads a file to look at.
    pub async fn file_text(this: Instance<Self>, id: String) -> Result<ComposerFileText, String> {
        let reply = this.with(|own| own.shared.file_text(&id))?;
        told(reply.await).map(Into::into)
    }

    /// Uploads a file again.
    pub fn retry_attachment(&self, id: String) {
        self.shared.retry(&id);
    }

    /// Removes all files.
    pub fn clear(&self) {
        self.shared.start_with(Vec::new());
    }

    /// The text went into the chat's next message: its files do too.
    pub fn move_to_message(&self) {
        self.shared
            .move_files(&Shared::of(self.shared.target.clone()));
    }
}

fn new_files(files: Vec<ComposerFile>) -> Vec<logic::NewFile> {
    let files = files.into_iter();
    files
        .filter_map(|file| match (file.path, file.bytes) {
            (Some(path), _) => Some(logic::NewFile::Path(path.into())),
            (None, Some(bytes)) => Some(logic::NewFile::Bytes {
                name: file.name,
                bytes,
                window: file.window.map(|window| logic::CapturedWindow {
                    app: window.app,
                    title: window.title,
                    taken_at: window.taken_at,
                }),
            }),
            (None, None) => None,
        })
        .collect()
}

/// Everything the composer of one target needs. All instances of a target share what the user
/// typed, attached and chose.
#[class]
pub struct Composer {
    shared: Rc<Shared>,
    shown: Cell<bool>,
}

impl Drop for Composer {
    fn drop(&mut self) {
        self.close();
    }
}

fn client() -> Result<Arc<Client>, String> {
    live::client().ok_or_else(|| OFFLINE.to_owned())
}

fn told<T>(result: Result<T, CommandError>) -> Result<T, String> {
    result.map_err(|error| logic::error_text(&error))
}

fn show_stash(stashed: &[logic::Stashed]) {
    STASH.with(|stash| stash.set(stashed.iter().map(ComposerStashed::from).collect()));
}

/// Reads what was put aside and the files of messages that were not sent.
fn start(client: &Client) {
    if STARTED.with(|started| started.replace(true)) {
        return;
    }
    attachments::loading();
    let (Ok(folder), Ok(files)) = (folder(), files_folder()) else {
        attachments::loaded(Err("The folder for drafts is unavailable.".to_owned()));
        STARTED.set(false);
        return;
    };
    let stash = logic::read_stash(client, folder.clone());
    let kept = logic::read_kept(client, folder, files);
    keep_running(async move {
        match kept.await {
            Ok((kept, changed)) => {
                attachments::restore(kept, changed);
                attachments::loaded(Ok(()));
            }
            Err(error) => {
                attachments::loaded(Err(logic::error_text(&error)));
                STARTED.set(false);
            }
        }
    });
    keep_running(async move {
        match stash.await {
            Ok(stashed) => show_stash(&stashed),
            Err(error) => eprintln!("vanish: {error}"),
        }
    });
}

fn shared_at(place: ComposerPlace) -> Rc<Shared> {
    let shared = Shared::of(Target {
        server: ServerKey::new(place.server),
        thread: place.thread.map(|thread| thread.as_str().into()),
        project: place.project.map(|project| project.as_str().into()),
    });
    if let Some(client) = live::client() {
        start(&client);
    }
    shared
}

impl Composer {
    fn chat(&self) -> Result<ChatKey, String> {
        self.shared.chat().ok_or_else(|| NO_CHAT.to_owned())
    }

    fn server(&self) -> Result<(Arc<Client>, Arc<ServerSnapshot>), String> {
        let client = client()?;
        let server = client.server(&self.shared.target.server);
        server
            .map(|server| (client, server))
            .ok_or_else(|| OFFLINE.to_owned())
    }

    /// The chosen model as the server takes it.
    fn wire_selection(
        &self,
        selection: Option<logic::Selection>,
    ) -> Result<Option<vanish_client::contracts::ModelSelection>, String> {
        let (_, server) = self.server()?;
        selection
            .map(|selection| logic::wire_selection(server.config.as_deref(), &selection))
            .transpose()
    }

    fn made(&self, thread: &Id) -> ComposerChat {
        ComposerChat {
            server: self.shared.target.server.to_string(),
            thread: thread.to_string(),
        }
    }

    /// Notes that an answer is on its way, or tells that one is already.
    fn begin(&self, request: &str, answer: Option<JsonValue>) -> Option<Id> {
        let command = self
            .shared
            .local
            .borrow_mut()
            .answers
            .begin(request, answer)?;
        self.shared.reread(Stale::CHAT);
        Some(command)
    }

    /// Sends an answer to its end. A refused one brings the request back.
    fn answered(
        &self,
        request: String,
        command: Id,
        reply: logic::Reply<()>,
    ) -> live::Kept<Result<(), String>> {
        let shared = Rc::clone(&self.shared);
        keep_running(async move {
            let outcome = reply.await;
            shared
                .local
                .borrow_mut()
                .answers
                .finish(&request, &command, &outcome);
            shared.reread(Stale::CHAT);
            told(outcome)
        })
    }

    fn respond(
        &self,
        thread: &str,
        request: String,
        answer: logic::RequestAnswer,
    ) -> Result<Option<live::Kept<Result<(), String>>>, String> {
        let client = client()?;
        let Some(command) = self.begin(&request, Some(answer.value())) else {
            return Ok(None);
        };
        let chat = ChatKey::new(self.shared.target.server.clone(), thread);
        let id: Id = request.as_str().into();
        let reply = logic::answer_request(&client, &chat, &id, answer, &command);
        Ok(Some(self.answered(request, command, reply)))
    }

    fn command(
        &self,
        command: ThreadCommand,
    ) -> Result<vanish_client::Pending<vanish_client::Receipt>, String> {
        Ok(client()?.thread_command(self.chat()?, command))
    }

    fn compose(&self, id: &str) -> Result<Leaving, String> {
        let (client, server) = self.server()?;
        let (message, attachments) = self.shared.staged(id)?;
        let [destination] = message.destinations.as_slice() else {
            return Err("The message has no single destination.".into());
        };
        if destination.model.is_some() {
            return Err("The selected models changed. Try again.".into());
        }
        let files = self.shared.take_for_sending(&attachments)?;
        let outgoing = match self.outgoing(&message, &files, destination) {
            Ok(outgoing) => outgoing,
            Err(problem) => {
                self.shared.give_back(files);
                return Err(problem);
            }
        };
        let queued = outgoing.delivery == vanish_client::Delivery::Queue;
        let sending = logic::send(&client, &server.key, outgoing);
        if queued {
            let mut local = self.shared.local.borrow_mut();
            local.sent.push(sending.message.clone());
        }
        Ok(Leaving { files, sending })
    }

    /// The exact message and choices saved before the field was cleared.
    fn outgoing(
        &self,
        message: &logic::PendingSend,
        files: &attachments::Taken,
        destination: &logic::Destination,
    ) -> Result<logic::Outgoing, String> {
        let client = client()?;
        let intent = message
            .intent
            .as_ref()
            .ok_or("The message has not been confirmed.")?;
        let thread = Id::from(destination.thread.as_str());
        let contexts = read_contexts(message.contexts.clone())?;
        let selection = destination
            .model
            .clone()
            .or_else(|| intent.selection.clone());
        let selection = self.wire_selection(selection)?;
        let linked = logic::linked_threads(&client.servers(), &message.text);
        let (text, context) =
            logic::message_text(&message.text, &contexts, &linked, !files.is_empty());
        let target = if self.shared.target.thread.is_some() {
            logic::OutgoingTarget::Chat(thread)
        } else {
            logic::OutgoingTarget::New {
                thread,
                project: self.shared.target.project.clone(),
                workspace: intent.workspace.clone(),
                group: intent.group.clone(),
                title: logic::title_seed(&message.text, &contexts, files.first_name().as_deref()),
            }
        };
        Ok(logic::Outgoing {
            id: destination.message.as_str().into(),
            target,
            text,
            context,
            attachments: files.stored(),
            selection,
            runtime_mode: intent.runtime_mode,
            interaction_mode: intent.interaction_mode,
            delivery: intent.delivery,
            fresh_context: intent.fresh_context,
            compact_first: intent.compact_first,
            was_away: intent.timing == logic::SendTiming::OnReconnect,
        })
    }
}

fn read_contexts(contexts: JsonValue) -> Result<Vec<logic::DraftContext>, String> {
    serde_json::from_value(contexts)
        .map_err(|_| "What is attached to the message cannot be read.".to_owned())
}

/// A message on its way, with the files to give back when it does not arrive.
struct Leaving {
    files: attachments::Taken,
    sending: logic::Sending,
}

fn workspace(choice: Option<types::ComposerWorkspace>) -> Workspace {
    match choice {
        None => Workspace::Root { branch: None },
        Some(choice) => match (choice.mode, choice.worktree_path) {
            (ComposerWorkspaceMode::Worktree, _) => Workspace::NewWorktree {
                base_ref: choice.branch,
                branch: None,
                start_from_origin: Some(choice.start_from_origin),
                repositories: choice.repositories,
                repositories_branch: choice.repositories_branch,
            },
            (ComposerWorkspaceMode::Local, Some(path)) => Workspace::ExistingWorktree {
                path,
                branch: choice.branch,
            },
            (ComposerWorkspaceMode::Local, None) => Workspace::Root {
                branch: choice.branch,
            },
        },
    }
}

#[class]
impl Composer {
    /// The composer of a chat, or without one of the new chat of a project.
    pub fn new(server: String, thread: Option<String>, project: Option<String>) -> Self {
        let shared = shared_at(ComposerPlace {
            server,
            thread,
            project,
        });
        shared.enter();
        Self {
            shared,
            shown: Cell::new(true),
        }
    }

    /// A chat as a part of a message to another one, as picking it after @ puts it there.
    pub fn chat_link(thread: String, title: String) -> String {
        logic::thread_link(&thread, &title)
    }

    /// What was attached at one place goes to another, with what was chosen for a new chat.
    pub async fn hand_over(from: ComposerPlace, to: ComposerPlace) -> Result<u32, String> {
        attachments::ready().await?;
        let to = shared_at(to);
        shared_at(from).hand_over(&to)?;
        to.persist().await?;
        Ok(u32::try_from(to.local.borrow().items.len()).unwrap_or(u32::MAX))
    }

    /// How many attachments came back from disk for a draft that may have moved.
    pub async fn draft_file_count(place: ComposerPlace) -> Result<u32, String> {
        attachments::ready().await?;
        Ok(u32::try_from(shared_at(place).local.borrow().items.len()).unwrap_or(u32::MAX))
    }

    /// Returns an unsent message after the journal and its attachments have loaded.
    pub async fn recover(place: ComposerPlace) -> Result<Option<ComposerRecovery>, String> {
        attachments::ready().await?;
        shared_at(place).recover().await
    }

    /// Check the current files in the same turn that the shell checks and clears the field.
    pub fn finish_recovery(place: ComposerPlace, id: String, unchanged: bool) -> bool {
        shared_at(place).finish_recovery(&id, unchanged)
    }

    /// Records that the recovered message is safe in the editor again.
    pub async fn restored(place: ComposerPlace, id: String) -> Result<(), String> {
        attachments::ready().await?;
        let shared = shared_at(place);
        keep_running(async move { shared.restored(&id).await }).await
    }

    /// Hears when a draft cannot be saved and when saving works again.
    pub fn on_journal_error(#[args(problem)] listener: Callback<Option<String>>) -> Stop {
        if let Some(problem) = current_problem() {
            live::tell(&listener, Some(problem));
        }
        let id = JOURNAL_ERRORS.with(|listeners| listeners.add(listener));
        Stop::new(move || {
            let _ = JOURNAL_ERRORS.try_with(|listeners| listeners.remove(id));
        })
    }

    /// Retries pending writes without sending a message to the server.
    pub async fn retry_journal() -> Result<(), String> {
        let ids = state::flush_next().await;
        attachments::flush().await?;
        ids
    }

    /// Persists the outgoing message and returns the id to use across retries.
    pub async fn stage(
        this: Instance<Self>,
        message: ComposerMessage,
        models: Vec<ComposerModelSelection>,
        deferred: bool,
    ) -> Result<String, String> {
        attachments::ready().await?;
        let shared = this.with(|composer| Rc::clone(&composer.shared));
        keep_running(async move { shared.stage(message, models, deferred).await }).await
    }

    /// Throws away what was attached at a place.
    pub fn drop_files(place: ComposerPlace) {
        shared_at(place).drop_files();
    }

    /// The screen goes away. What the user attached and chose stays for the next one.
    pub fn close(&self) {
        if self.shown.replace(false) {
            self.shared.leave();
        }
    }

    /// Whether anything can be sent.
    pub fn status(&self) -> ComposerStatus {
        self.shared.parts().status.now()
    }

    /// Hears when that changes.
    pub fn on_status(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().status.on_change(listener)
    }

    /// The turn a message would follow or reach.
    pub fn turn(&self) -> ComposerTurn {
        self.shared.parts().turn.now()
    }

    /// Hears when that changes.
    pub fn on_turn(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().turn.on_change(listener)
    }

    /// What the agent waits for.
    pub fn requests(&self) -> Vec<ComposerRequest> {
        self.shared.parts().requests.now()
    }

    /// Hears when that changes.
    pub fn on_requests(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().requests.on_change(listener)
    }

    /// The messages that wait for the turn to end.
    pub fn queue(&self) -> Vec<ComposerQueuedMessage> {
        self.shared.parts().queue.now()
    }

    /// Hears when they change.
    pub fn on_queue(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().queue.on_change(listener)
    }

    /// What the agent works towards.
    pub fn goal(&self) -> Option<ComposerGoal> {
        self.shared.parts().goal.now()
    }

    /// Hears when that changes.
    pub fn on_goal(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().goal.on_change(listener)
    }

    /// What to know before sending.
    pub fn notices(&self) -> Vec<ComposerNotice> {
        self.shared.parts().notices.now()
    }

    /// Hears when that changes.
    pub fn on_notices(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().notices.on_change(listener)
    }

    /// How full the agent's memory of the chat is.
    pub fn context(&self) -> Option<ComposerContextUse> {
        self.shared.parts().context.now()
    }

    /// Hears when that changes.
    pub fn on_context(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().context.on_change(listener)
    }

    /// Tokens worth summarizing before the next message.
    pub fn compaction(&self) -> Option<f64> {
        self.shared.parts().compaction.now()
    }

    /// Hears when that changes.
    pub fn on_compaction(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().compaction.on_change(listener)
    }

    /// The accounts and their models.
    pub fn providers(&self) -> Vec<ComposerProvider> {
        self.shared.parts().providers.now()
    }

    /// Hears when they change.
    pub fn on_providers(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().providers.on_change(listener)
    }

    /// The models with a star, as `instance/slug`.
    pub fn favorites(&self) -> Vec<String> {
        self.shared.parts().favorites.now()
    }

    /// Hears when they change.
    pub fn on_favorites(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().favorites.on_change(listener)
    }

    /// What the next message is sent with.
    pub fn choice(&self) -> ComposerChoice {
        self.shared.parts().choice.now()
    }

    /// Hears when that changes.
    pub fn on_choice(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().choice.on_change(listener)
    }

    /// The accounts this chat can go on with.
    pub fn switchable(&self) -> Vec<String> {
        self.shared.parts().switchable.now()
    }

    /// Hears when they change.
    pub fn on_switchable(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().switchable.on_change(listener)
    }

    /// The machines a new chat can start on.
    pub fn machines(&self) -> Vec<ComposerMachine> {
        self.shared.parts().machines.now()
    }

    /// Hears when they change.
    pub fn on_machines(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().machines.on_change(listener)
    }

    /// The files of the next message.
    pub fn attachments(&self) -> Vec<ComposerAttachment> {
        self.shared.parts().attachments.now()
    }

    /// Hears when they change.
    pub fn on_attachments(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().attachments.on_change(listener)
    }

    /// The messages put aside, the same for all chats.
    pub fn stashed(&self) -> Vec<ComposerStashed> {
        STASH.with(|stash| stash.now())
    }

    /// Hears when they change.
    pub fn on_stashed(&self, listener: Callback<()>) -> Stop {
        STASH.with(|stash| stash.on_change(listener))
    }

    /// Marks a model, given as `instance/slug`, as a favorite, or no longer.
    pub async fn set_favorite(this: Instance<Self>, model: String, on: bool) -> Result<(), String> {
        let reply = this.with(|composer| {
            let (instance, slug) = model.split_once('/').ok_or("There is no such model.")?;
            let server = composer.shared.target.server.clone();
            Ok::<_, String>(logic::set_favorite(&*client()?, server, instance, slug, on))
        })?;
        told(reply.await)
    }

    /// Another model for the next message. A chat keeps it.
    pub async fn set_selection(
        this: Instance<Self>,
        selection: ComposerModelSelection,
    ) -> Result<(), String> {
        let started = this.with(|composer| {
            let selection = logic::Selection::from(selection);
            let wire = composer.wire_selection(Some(selection.clone()))?;
            composer.shared.choose_selection(selection.clone());
            composer.shared.reread(Stale::CHAT);
            let (Some(chat), Some(wire)) = (composer.shared.chat(), wire) else {
                return Ok(None);
            };
            let reply = logic::set_selection(&*client()?, chat, wire);
            let shared = Rc::clone(&composer.shared);
            Ok::<_, String>(Some(keep_running(async move {
                let outcome = reply.await;
                shared.finish_selection(&selection, outcome.is_ok());
                shared.reread(Stale::CHAT);
                told(outcome)
            })))
        })?;
        match started {
            Some(work) => work.await,
            None => Ok(()),
        }
    }

    /// What the agent may do without asking.
    pub async fn set_runtime_mode(
        this: Instance<Self>,
        mode: ComposerRuntimeMode,
    ) -> Result<(), String> {
        let started = this.with(|composer| {
            composer.shared.choose_runtime_mode(mode.into());
            composer.shared.reread(Stale::CHAT);
            if composer.shared.target.thread.is_none() {
                return Ok(None);
            }
            let reply = composer.command(ThreadCommand::SetRuntimeMode(mode.into()))?;
            let shared = Rc::clone(&composer.shared);
            Ok::<_, String>(Some(keep_running(async move {
                let outcome = reply.await;
                shared.finish_runtime_mode(mode.into(), outcome.is_ok());
                shared.reread(Stale::CHAT);
                told(outcome.map(drop))
            })))
        })?;
        match started {
            Some(work) => work.await,
            None => Ok(()),
        }
    }

    /// Whether the agent works or only plans.
    pub async fn set_interaction_mode(
        this: Instance<Self>,
        mode: ComposerInteractionMode,
    ) -> Result<(), String> {
        let started = this.with(|composer| {
            composer.shared.choose_interaction_mode(mode.into());
            composer.shared.reread(Stale::CHAT);
            if composer.shared.target.thread.is_none() {
                return Ok(None);
            }
            let reply = composer.command(ThreadCommand::SetInteractionMode(mode.into()))?;
            let shared = Rc::clone(&composer.shared);
            Ok::<_, String>(Some(keep_running(async move {
                let outcome = reply.await;
                shared.finish_interaction_mode(mode.into(), outcome.is_ok());
                shared.reread(Stale::CHAT);
                told(outcome.map(drop))
            })))
        })?;
        match started {
            Some(work) => work.await,
            None => Ok(()),
        }
    }

    /// The machine of this project with the most room, when the user lets Vanish choose it.
    pub async fn least_busy(this: Instance<Self>) -> Result<Option<String>, String> {
        let asked = this.with(|composer| {
            let shares = machines::shares()?;
            let target = &composer.shared.target;
            let client = live::client()?;
            let selection = composer.shared.selection()?;
            let reply = logic::least_busy(
                &client,
                target.server.clone(),
                target.project.clone()?,
                selection.clone(),
                shares.clone(),
            );
            Some((reply, selection, shares))
        });
        match asked {
            Some((asked, selection, shares)) => {
                let chosen = told(asked.await)?;
                let still_wanted = this
                    .with(|composer| composer.shared.selection().as_ref() == Some(&selection))
                    && machines::shares().as_ref() == Some(&shares);
                Ok(chosen
                    .filter(|_| still_wanted)
                    .map(|server| server.to_string()))
            }
            None => Ok(None),
        }
    }

    /// What the user wrote in this chat, 0 for the newest. Older messages are loaded for it.
    pub async fn history(this: Instance<Self>, before: u32) -> Result<Option<String>, String> {
        let Some(key) = this.with(|composer| composer.shared.chat()) else {
            return Ok(None);
        };
        let before = usize::try_from(before).unwrap_or(usize::MAX);
        let chat = || live::client().and_then(|client| client.chat(&key));
        for _ in 0..=EARLIER_PAGES {
            let Some(now) = chat() else {
                return Ok(None);
            };
            let data = now.data.as_deref();
            let found = data.and_then(|data| logic::written_before(data, before));
            if found.is_some() || data.is_none() || !now.has_more_history {
                return Ok(found);
            }
            client()?.load_earlier(key.clone(), History::Page);
            for _ in 0..EARLIER_WAITS {
                timer(Duration::from_millis(50)).await;
                if chat().is_none_or(|chat| !chat.loading_history) {
                    break;
                }
            }
        }
        Ok(None)
    }

    /// What fills the agent's memory of the chat, the largest first; null while no agent runs.
    pub async fn context_parts(
        this: Instance<Self>,
    ) -> Result<Option<Vec<ComposerContextPart>>, String> {
        let Some(chat) = this.with(|composer| composer.shared.chat()) else {
            return Ok(None);
        };
        let client = client()?;
        let parts = told(logic::context_parts(&client, chat).await)?;
        Ok(parts.map(|parts| parts.into_iter().map(Into::into).collect()))
    }

    /// The permission modes that the user's own settings of the agent turn off here.
    pub async fn mode_limits(this: Instance<Self>) -> Result<Vec<ComposerModeLimit>, String> {
        let reply = this.with(|composer| {
            let (client, server) = composer.server()?;
            let chosen = composer
                .shared
                .selection()
                .zip(composer.shared.folder(&server));
            Ok::<_, String>(chosen.map(|(selection, folder)| {
                logic::mode_limits(&client, server.key.clone(), &selection.instance, &folder)
            }))
        })?;
        let Some(reply) = reply else {
            return Ok(Vec::new());
        };
        let limits = told(reply.await)?.into_iter();
        Ok(limits
            .map(|(mode, why)| ComposerModeLimit {
                mode: mode.into(),
                why: why.to_owned(),
            })
            .collect())
    }

    /// What the file of a skill tells the agent.
    pub async fn skill_text(this: Instance<Self>, name: String) -> Result<String, String> {
        let reply = this.with(|composer| {
            let (client, server) = composer.server()?;
            let place = server.config.as_deref().zip(composer.shared.selection());
            let folder = composer.shared.folder(&server);
            let file = place.zip(folder.as_deref());
            let file = file.and_then(|((config, selection), folder)| {
                logic::skill_file(config, &selection, folder, &name)
            });
            let (Some(file), Some(folder)) = (file, folder) else {
                return Err("The skill has no file here.".to_owned());
            };
            Ok(logic::skill_text(
                &client,
                server.key.clone(),
                &folder,
                &file,
            ))
        })?;
        told(reply.await)
    }

    /// A pasted address of a chat as the message names the chat, when its agent can read it.
    pub fn pasted_chat(&self, text: String) -> Option<String> {
        let server = &self.shared.target.server;
        let address = text.trim().strip_prefix("vanish://thread/")?;
        let thread = address.strip_prefix(server.as_str())?.strip_prefix('/')?;
        let known = live::client()?.server(server)?;
        let thread = known.chats.threads.get(thread)?;
        Some(logic::thread_link(thread.id.as_str(), &thread.title))
    }

    /// Attaches files. Resolves to links for the message to those that stay where they are.
    /// `resize` makes large pictures smaller, as the models do anyway.
    pub async fn attach(
        this: Instance<Self>,
        files: Vec<ComposerFile>,
        resize: bool,
    ) -> Result<String, String> {
        let shared = this.with(|composer| Rc::clone(&composer.shared));
        keep_running(shared.attach(new_files(files), resize)).await
    }

    /// Removes a file from the message.
    pub fn detach(&self, id: String) {
        self.shared.detach(&id);
    }

    /// Reads a file to look at.
    pub async fn file_text(this: Instance<Self>, id: String) -> Result<ComposerFileText, String> {
        let reply = this.with(|own| own.shared.file_text(&id))?;
        told(reply.await).map(Into::into)
    }

    /// Uploads a file again.
    pub fn retry_attachment(&self, id: String) {
        self.shared.retry(&id);
    }

    /// Whether a text has a key or password of a known form in it.
    pub fn has_key(&self, text: String) -> bool {
        !logic::pasted_keys(&text).is_empty()
    }

    /// Keeps the keys of a text in private files and gives the text with the files' names.
    pub async fn secure(this: Instance<Self>, text: String) -> Result<String, String> {
        let reply = this.with(|composer| {
            let keys = logic::pasted_keys(&text);
            let chat = composer.shared.chat_to_be();
            Ok::<_, String>(logic::secure_text(&*client()?, chat, text, keys))
        })?;
        told(reply.await)
    }

    /// A text that is one key and nothing else.
    pub fn only_key(&self, text: String) -> Option<ComposerPastedKey> {
        let mut keys = logic::pasted_keys(&text);
        let key = keys.pop().filter(|_| keys.is_empty())?;
        let outside = [text.get(..key.line.start)?, text.get(key.line.end..)?];
        let alone = outside.iter().all(|rest| rest.trim().is_empty());
        alone.then_some(ComposerPastedKey {
            name: key.name,
            value: key.value,
        })
    }

    /// The same for one value under a name.
    pub async fn store_secret(
        this: Instance<Self>,
        name: String,
        value: String,
    ) -> Result<String, String> {
        let reply = this.with(|composer| {
            let chat = composer.shared.chat_to_be();
            Ok::<_, String>(logic::keep_secret(&*client()?, chat, name, value))
        })?;
        told(reply.await)
    }

    /// The worktree that the new chat is to work in; null for the project's own folder.
    pub fn work_in(&self, worktree: Option<String>) {
        self.shared.work_in(worktree);
    }

    /// When the commands and skills of the folder were last found to be others; null before they
    /// are known. What `suggest` answered before can be out of date then.
    pub fn skills(&self) -> Option<String> {
        self.shared.parts().skills.now()
    }

    /// Hears when that changes.
    pub fn on_skills(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().skills.on_change(listener)
    }

    /// What can follow a marker. An older question than the newest has no answers. `skills` lists
    /// them among the commands too.
    pub async fn suggest(
        this: Instance<Self>,
        marker: ComposerSuggestionMarker,
        query: String,
        at_start: bool,
        skills: bool,
    ) -> Result<Vec<ComposerSuggestion>, String> {
        let (shared, asked) = this.with(|composer| {
            let mut local = composer.shared.local.borrow_mut();
            local.asked += 1;
            (Rc::clone(&composer.shared), local.asked)
        });
        if marker != ComposerSuggestionMarker::Mention {
            return this
                .with(|composer| composer.suggest_commands(marker, &query, at_start, skills));
        }
        let old = || shared.local.borrow().asked != asked;
        if !query.trim().is_empty() {
            timer(TYPING).await;
            if old() {
                return Ok(Vec::new());
            }
        }
        let (mut found, files) = this.with(|composer| {
            let (client, server) = composer.server()?;
            let own = composer.shared.target.thread.as_ref();
            let mut threads = logic::suggest_threads(&server, own, &query);
            let project = composer.shared.project(&server);
            if let Some(config) = server.config.as_deref() {
                threads.extend(logic::suggest_models(config, project.as_deref(), &query));
            }
            threads.extend(logic::suggest_projects(&server, project.as_ref(), &query));
            let folder = composer.shared.folder(&server);
            let files = folder
                .map(|folder| logic::find_files(&client, server.key.clone(), &folder, &query));
            Ok::<_, String>((threads, files))
        })?;
        if let Some(files) = files {
            match files.await {
                Ok(files) => found.extend(logic::suggest_files(files)),
                Err(error) if found.is_empty() => return Err(logic::error_text(&error)),
                Err(_) => {}
            }
        }
        if old() {
            return Ok(Vec::new());
        }
        Ok(found.into_iter().map(ComposerSuggestion::from).collect())
    }

    /// Sends a message. Resolves to its chat, a new one for a new chat.
    pub async fn send(this: Instance<Self>, id: String) -> Result<ComposerChat, String> {
        let work = this.with(|composer| {
            let Leaving { files, sending } = composer.compose(&id)?;
            let made = composer.made(&sending.chat);
            let shared = Rc::clone(&composer.shared);
            Ok::<_, String>(keep_running(async move {
                let outcome = sending.reply.await;
                {
                    let mut local = shared.local.borrow_mut();
                    local.sent.retain(|message| *message != sending.message);
                    if outcome.is_ok() {
                        local.pending = None;
                    }
                }
                if outcome.is_ok() {
                    shared.release(files, true);
                    if shared.target.thread.is_none() {
                        shared.forget_choices();
                    }
                    // Report local storage trouble separately from the server receipt.
                    let _ = shared.persist().await;
                } else {
                    shared.give_back(files);
                }
                shared.reread(Stale::CHAT);
                told(outcome).map(|()| made)
            }))
        })?;
        work.await
    }

    /// Sends the first message to several models at once, each in a chat of its own. Resolves to
    /// why it did not arrive, for each of them; null where it did.
    pub async fn send_to_models(
        this: Instance<Self>,
        id: String,
    ) -> Result<Vec<Option<String>>, String> {
        let work = this.with(|composer| {
            let (client, server) = composer.server()?;
            let (message, attachments) = composer.shared.staged(&id)?;
            if message.destinations.is_empty()
                || message.destinations.iter().any(|to| to.model.is_none())
            {
                return Err("The selected models changed. Try again.".to_owned());
            }
            let files = composer.shared.take_for_sending(&attachments)?;
            let each = message
                .destinations
                .iter()
                .map(|to| composer.outgoing(&message, &files, to));
            let all = match each.collect::<Result<Vec<_>, String>>() {
                Ok(all) => all,
                Err(problem) => {
                    composer.shared.give_back(files);
                    return Err(problem);
                }
            };
            let replies: Vec<_> = all
                .into_iter()
                .map(|outgoing| logic::send(&client, &server.key, outgoing))
                .collect();
            let shared = Rc::clone(&composer.shared);
            Ok::<_, String>(keep_running(async move {
                let mut problems = Vec::with_capacity(replies.len());
                for sending in replies {
                    let problem = told(sending.reply.await).err();
                    if problem.is_none() {
                        let more = {
                            let mut local = shared.local.borrow_mut();
                            local.pending.as_mut().is_some_and(|pending| {
                                pending
                                    .destinations
                                    .retain(|to| to.message != *sending.message);
                                !pending.destinations.is_empty()
                            })
                        };
                        if more {
                            let _ = shared.persist().await;
                        }
                    }
                    problems.push(problem);
                }
                if problems.iter().all(Option::is_none) {
                    shared.local.borrow_mut().pending = None;
                    shared.release(files, true);
                    shared.forget_choices();
                    let _ = shared.persist().await;
                } else {
                    shared.give_back(files);
                }
                shared.reread(Stale::CHAT);
                problems
            }))
        })?;
        Ok(work.await)
    }

    /// A new chat starts with the model and the mode of a chat of its server, unless its project
    /// has its own or the user chooses others.
    pub fn start_like(&self, thread: String) {
        let of = Target {
            server: self.shared.target.server.clone(),
            thread: Some(thread.as_str().into()),
            project: None,
        };
        let (selection, mode) = Shared::of(of).inherited();
        self.shared.start_like(selection, mode);
    }

    /// Stops the turn.
    pub async fn stop(this: Instance<Self>) -> Result<(), String> {
        let work = this.with(|composer| {
            let run: Option<Id> = composer
                .shared
                .parts()
                .turn
                .now()
                .run_id
                .map(|run| run.as_str().into());
            let reply = composer.command(ThreadCommand::Interrupt { run: run.clone() })?;
            let shared = Rc::clone(&composer.shared);
            shared.local.borrow_mut().stop = Some(logic::StopPress { run, at: now() });
            shared.reread(Stale::CHAT);
            Ok::<_, String>(keep_running(async move {
                let outcome = reply.await;
                if outcome.is_err() {
                    shared.local.borrow_mut().stop = None;
                    shared.reread(Stale::CHAT);
                }
                told(outcome.map(drop))
            }))
        })?;
        work.await
    }

    /// Goes on where the agent was cut off, or with the messages that wait.
    pub async fn resume(this: Instance<Self>) -> Result<(), String> {
        let reply = this.with(|composer| {
            let selection = composer.wire_selection(composer.shared.selection())?;
            Ok::<_, String>(logic::resume(&*client()?, composer.chat()?, selection))
        })?;
        told(reply.await)
    }

    /// Sends a waiting message now.
    pub async fn send_queued(this: Instance<Self>, run_id: String) -> Result<(), String> {
        let reply = this.with(|composer| {
            Ok::<_, String>(logic::send_queued(
                &*client()?,
                composer.chat()?,
                run_id.as_str().into(),
            ))
        })?;
        told(reply.await)
    }

    /// A waiting message to edit: its text, what stands beside it, the model and the modes it waits
    /// with.
    /// Its files are those of the text `slot` from now on, and it is not sent before it was saved or
    /// [closed](Self::close_queued). Null when it no longer waits or the client cannot hold it.
    pub fn open_queued(&self, run_id: String, slot: String) -> Option<ComposerQueuedEdit> {
        let client = live::client()?;
        let key = self.shared.chat()?;
        let chat = client.chat(&key)?;
        let written = logic::waiting(chat.data.as_deref()?, &run_id)?;
        if !client.set_editing(key, run_id.as_str().into(), true) {
            return None;
        }
        Shared::at(self.shared.target.clone(), Some(slot)).start_with(written.attachments);
        Some(ComposerQueuedEdit {
            text: written.text,
            contexts: JsonValue::Array(written.contexts),
            selection: Some(written.selection.into()),
            modes: client
                .server(&self.shared.target.server)
                .and_then(|server| server.config.clone())
                .filter(|config| config.environment.capabilities.message_modes)
                .map(|_| written.modes.into()),
        })
    }

    /// The user no longer edits a waiting message: it goes out as it was.
    pub fn close_queued(&self, run_id: String) {
        if let (Some(client), Some(chat)) = (live::client(), self.shared.chat()) {
            client.set_editing(chat, run_id.as_str().into(), false);
        }
    }

    /// Changes a waiting message, with the files of the text `slot`.
    pub async fn edit_queued(
        this: Instance<Self>,
        run_id: String,
        slot: String,
        edit: ComposerQueuedEdit,
    ) -> Result<(), String> {
        let work = this.with(|composer| {
            let client = client()?;
            let chat = composer.chat()?;
            let contexts = read_contexts(edit.contexts)?;
            let selection = edit.selection.map(logic::Selection::from);
            let selection = composer.wire_selection(selection)?;
            let shared = Shared::at(composer.shared.target.clone(), Some(slot));
            let (attachments, sent) = shared.edit_files()?;
            let linked = logic::linked_threads(&client.servers(), &edit.text);
            let (text, context) =
                logic::message_text(&edit.text, &contexts, &linked, !attachments.is_empty());
            let edit = logic::QueuedEdit {
                text,
                context,
                attachments,
                selection,
                modes: edit.modes.map(Into::into),
            };
            let reply = logic::edit_queued(&client, &chat, &run_id, edit);
            Ok::<_, String>(keep_running(async move {
                let outcome = reply.await;
                shared.finish_edit(sent, &outcome);
                // Let the journal report its own retries without repeating a saved edit.
                let _ = shared.persist().await;
                told(outcome)
            }))
        })?;
        work.await
    }

    /// Moves a waiting message in front of another one, or to the end.
    pub async fn move_queued(
        this: Instance<Self>,
        run_id: String,
        before: Option<String>,
    ) -> Result<(), String> {
        let command = ThreadCommand::ReorderQueued {
            run: run_id.as_str().into(),
            before: before.map(|before| before.as_str().into()),
        };
        let reply = this.with(|composer| composer.command(command))?;
        told(reply.await.map(drop))
    }

    /// Takes a waiting message back.
    pub async fn remove_queued(this: Instance<Self>, run_id: String) -> Result<(), String> {
        let command = ThreadCommand::CancelQueued {
            run: run_id.as_str().into(),
        };
        let reply = this.with(|composer| composer.command(command))?;
        told(reply.await.map(drop))
    }

    /// Answers an approval. `thread` is the chat that asks: this one or a child of it.
    pub async fn decide(
        this: Instance<Self>,
        thread: String,
        request: String,
        decision: ComposerApprovalDecision,
        feedback: Option<String>,
    ) -> Result<(), String> {
        let answer = logic::RequestAnswer::Decision {
            decision: decision.into(),
            feedback,
        };
        match this.with(|composer| composer.respond(&thread, request, answer))? {
            Some(work) => work.await,
            None => Ok(()),
        }
    }

    /// Answers questions, by their ids, each with the files of a text.
    pub async fn answer(
        this: Instance<Self>,
        thread: String,
        request: String,
        answers: JsonValue,
        files: Vec<ComposerAnswerFiles>,
    ) -> Result<(), String> {
        let mut taken = Vec::new();
        let give_back = |taken: Vec<(Rc<Shared>, attachments::Taken)>| {
            for (shared, files) in taken {
                shared.give_back(files);
            }
        };
        let mut attached = BTreeMap::new();
        for answer in files {
            let target = this.with(|composer| composer.shared.target.clone());
            let shared = Shared::at(target, Some(answer.slot));
            match shared.take_all() {
                Ok(files) if files.is_empty() => {}
                Ok(files) => {
                    attached.insert(answer.question, files.stored());
                    taken.push((shared, files));
                }
                Err(problem) => {
                    give_back(taken);
                    return Err(problem);
                }
            }
        }
        let answer = logic::RequestAnswer::Answers {
            answers,
            files: attached,
        };
        let work = match this.with(|composer| composer.respond(&thread, request, answer)) {
            Ok(Some(work)) => work,
            refused => {
                give_back(taken);
                return refused.map(drop);
            }
        };
        let done = keep_running(async move {
            let outcome = work.await;
            if outcome.is_ok() {
                for (shared, files) in taken {
                    shared.release(files, true);
                }
            } else {
                give_back(taken);
            }
            outcome
        });
        done.await
    }

    /// Closes questions without an answer.
    pub async fn dismiss_question(
        this: Instance<Self>,
        thread: String,
        request: String,
    ) -> Result<(), String> {
        let answer = logic::RequestAnswer::Dismissed;
        match this.with(|composer| composer.respond(&thread, request, answer))? {
            Some(work) => work.await,
            None => Ok(()),
        }
    }

    /// Starts the work of a plan. Resolves to the new chat, when it was to be one.
    pub async fn implement(
        this: Instance<Self>,
        request: String,
        new_chat: bool,
    ) -> Result<Option<ComposerChat>, String> {
        let started = this.with(|composer| {
            let client = client()?;
            let chat = composer.chat()?;
            let requests = composer.shared.parts().requests.now();
            let plan = requests.into_iter().find(|asked| asked.id == request);
            let plan = plan
                .and_then(|asked| asked.plan)
                .ok_or("The plan is no longer open.")?;
            let plan = logic::ProposedPlan {
                title: plan.title,
                markdown: plan.markdown,
            };
            let selection = composer.wire_selection(composer.shared.selection())?;
            let Some(command) = composer.begin(&request, Some(JsonValue::Bool(new_chat))) else {
                return Ok(None);
            };
            let id: Id = request.as_str().into();
            let (made, reply) = if new_chat {
                let (thread, reply) = logic::implement_plan_in_new_chat(&client, chat, id, plan);
                (Some(composer.made(&thread)), reply)
            } else {
                (
                    None,
                    logic::implement_plan(&client, chat, id, plan, selection),
                )
            };
            Ok::<_, String>(Some((made, composer.answered(request, command, reply))))
        })?;
        match started {
            Some((made, work)) => work.await.map(|()| made),
            None => Ok(None),
        }
    }

    /// Puts a plan away; it stays in the chat.
    pub fn dismiss_plan(&self, request: String) {
        self.shared.local.borrow_mut().dismissed.insert(request);
        self.shared.reread(Stale::CHAT);
    }

    /// Gives the agent a secret, by the names of its fields. Null declines.
    pub async fn answer_secret(
        this: Instance<Self>,
        request: String,
        values: Option<BTreeMap<String, String>>,
    ) -> Result<(), String> {
        let started = this.with(|composer| {
            let client = client()?;
            let chat = composer.chat()?;
            let Some(command) = composer.begin(&request, None) else {
                return Ok(None);
            };
            let id: Id = request.as_str().into();
            let values = values.map(|values| values.into_iter().collect());
            let reply = logic::answer_secret(&client, &chat, &id, values);
            Ok::<_, String>(Some(composer.answered(request, command, reply)))
        })?;
        match started {
            Some(work) => work.await,
            None => Ok(()),
        }
    }

    /// Recheck after adding a project or a change of sign-in.
    pub fn refresh_handoff(&self, request: String) {
        self.shared.refresh_handoff(&request);
    }

    /// Lets the chat move to another machine. Without one the agent stays.
    pub async fn answer_handoff(
        this: Instance<Self>,
        request: String,
        selection: Option<String>,
        prompt: Option<String>,
        revision: Option<String>,
    ) -> Result<(), String> {
        let started = this.with(|composer| {
            let client = client()?;
            let chat = composer.chat()?;
            let place = selection
                .as_deref()
                .map(vanish_client::contracts::json::from_str)
                .transpose()
                .map_err(|error| error.to_string())?;
            let Some(command) = composer.begin(&request, None) else {
                return Ok(None);
            };
            let id: Id = request.as_str().into();
            let reply = logic::answer_handoff(&client, chat, &id, place, prompt, revision);
            Ok::<_, String>(Some(composer.answered(request, command, reply)))
        })?;
        match started {
            Some(work) => work.await,
            None => Ok(()),
        }
    }

    /// Does what a notice offers, or puts it away.
    pub async fn act(
        this: Instance<Self>,
        notice: String,
        action: Option<String>,
    ) -> Result<(), String> {
        let reply = this.with(|composer| {
            let Some(name) = action else {
                let server = &composer.shared.target.server;
                let forgets = logic::dismiss(&*client()?, server, composer.shared.chat(), &notice);
                composer.shared.local.borrow_mut().dismissed.insert(notice);
                composer.shared.reread(Stale::CHAT);
                return Ok(forgets);
            };
            let action = {
                let local = composer.shared.local.borrow();
                let mut notices = local.notices.iter().filter(|held| held.id == notice);
                let actions = notices.next().map(|held| held.actions.clone());
                let mut actions = actions.unwrap_or_default().into_iter();
                actions.find(|(action, _)| action.name() == name)
            };
            let (action, _) = action.ok_or("That is no longer possible.")?;
            Ok::<_, String>(logic::act(
                &*client()?,
                &composer.shared.target.server,
                composer.shared.chat(),
                action,
            ))
        })?;
        told(reply.await)
    }

    /// What the user may want to write next, as the provider expects it.
    pub fn next_prompt(&self) -> Option<String> {
        self.shared.parts().next_prompt.now()
    }

    /// Hears when that changes.
    pub fn on_next_prompt(&self, listener: Callback<()>) -> Stop {
        self.shared.parts().next_prompt.on_change(listener)
    }

    /// Puts that text away until the next answer.
    pub fn dismiss_next_prompt(&self) {
        self.shared.dismiss_next_prompt();
    }

    /// Goes on with the goal, or drops it.
    pub async fn set_goal(this: Instance<Self>, action: ComposerGoalAction) -> Result<(), String> {
        let step = match action {
            ComposerGoalAction::Resume => logic::GoalStep::Resume,
            ComposerGoalAction::Clear => logic::GoalStep::Clear,
        };
        let reply = this.with(|composer| {
            Ok::<_, String>(logic::change_goal(&*client()?, composer.chat()?, step))
        })?;
        told(reply.await)
    }

    /// Puts a text and the files aside. Resolves to the id they have there.
    /// The files are those of the message, or of the text `slot`.
    pub async fn stash(
        this: Instance<Self>,
        text: String,
        slot: Option<String>,
    ) -> Result<Option<String>, String> {
        let work = this.with(|composer| {
            let client = client()?;
            let folder = folder()?;
            let shared = Shared::at(composer.shared.target.clone(), slot);
            let files = shared.take_for_stash()?;
            let reply = logic::put_aside(&client, folder, text, files.files());
            Ok::<_, String>(keep_running(async move {
                let outcome = reply.await;
                match &outcome {
                    Ok(stashed) => {
                        show_stash(stashed);
                        shared.release(files, false);
                    }
                    Err(_) => shared.give_back(files),
                }
                told(outcome.map(|stashed| Some(stashed.first()?.id.clone())))
            }))
        })?;
        work.await
    }

    /// Keep ownership in the stash while the file journal and the field save their copies.
    pub async fn unstash(
        this: Instance<Self>,
        id: String,
        before: String,
    ) -> Result<ComposerRestoredPrompt, String> {
        attachments::ready().await?;
        let shared = this.with(|composer| Rc::clone(&composer.shared));
        keep_running(async move {
            let reply = logic::take_back(
                &*client()?,
                folder()?,
                id.into(),
                files_folder()?,
                shared.name(),
                before,
            );
            let taken = told(reply.await)?;
            shared.restore_stashed(taken.files)?;
            shared.persist().await?;
            Ok(ComposerRestoredPrompt {
                generation: taken.generation,
                text: taken.text,
                missing: taken.missing,
                files: u32::try_from(shared.local.borrow().items.len()).unwrap_or(u32::MAX),
            })
        })
        .await
    }

    /// Called only after saving the field and the comments in the destination.
    pub async fn finish_unstash(
        this: Instance<Self>,
        id: String,
        generation: String,
    ) -> Result<(), String> {
        let target = this.with(|composer| composer.shared.name());
        let reply = logic::remove_stashed(
            &*client()?,
            folder()?,
            id.into(),
            Some((target, generation)),
        );
        show_stash(&told(reply.await)?);
        Ok(())
    }

    /// Deletes a message that was put aside.
    pub async fn drop_stashed(this: Instance<Self>, id: String) -> Result<(), String> {
        let reply = this.with(|_| {
            Ok::<_, String>(logic::remove_stashed(
                &*client()?,
                folder()?,
                id.as_str().into(),
                None,
            ))
        })?;
        let left = told(reply.await)?;
        show_stash(&left);
        Ok(())
    }

    /// Opens a chat beside this one that knows what was said.
    pub async fn start_side_chat(
        this: Instance<Self>,
        text: String,
    ) -> Result<ComposerChat, String> {
        let (made, reply) = this.with(|composer| {
            let selection = composer.wire_selection(composer.shared.selection())?;
            let mode = composer.shared.parts().choice.now().runtime_mode.into();
            let (thread, reply) =
                logic::start_side_chat(&*client()?, composer.chat()?, text, selection, mode);
            Ok::<_, String>((composer.made(&thread), reply))
        })?;
        told(reply.await).map(|()| made)
    }

    /// Makes a new chat that goes on after the last answer.
    pub async fn fork(this: Instance<Self>) -> Result<ComposerChat, String> {
        let (made, reply) = this.with(|composer| {
            let (thread, reply) = logic::fork(&*client()?, composer.chat()?);
            Ok::<_, String>((composer.made(&thread), reply))
        })?;
        told(reply.await).map(|()| made)
    }
}

impl Composer {
    fn suggest_commands(
        &self,
        marker: ComposerSuggestionMarker,
        query: &str,
        at_start: bool,
        skills: bool,
    ) -> Result<Vec<ComposerSuggestion>, String> {
        let (client, server) = self.server()?;
        let chat = self.shared.chat().and_then(|chat| client.chat(&chat));
        let selection = self.shared.selection();
        let folder = self.shared.folder(&server);
        let place = logic::Place {
            chat: chat.as_ref().and_then(|chat| chat.data.as_deref()),
            config: server.config.as_deref(),
            selection: selection.as_ref(),
            folder: folder.as_deref(),
            skills_are_commands: skills,
        };
        let found = logic::suggest(place, marker.into(), query, at_start);
        Ok(found.into_iter().map(ComposerSuggestion::from).collect())
    }
}
