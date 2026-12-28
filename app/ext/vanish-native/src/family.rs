//! The chats and agents that belong to a chat: `vanish_client::panel::family` works them out, this
//! follows them for TSX.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use nsh_core::prelude::*;
use serde_json::{Value, json};
use vanish_client::contracts::{
    OrchestrationV2Command, OrchestrationV2GetThreadFamilyInput,
    OrchestrationV2GetThreadTitlesInput, OrchestrationV2StopWorkflowInput, methods,
};
use vanish_client::panel::family::{
    self, Kind, Missing, Relation, Row, Stop as StopTarget, Toggled, Tone, Unlisted,
};
use vanish_client::{ChatKey, Client, Id, ServerKey, ThreadCommand};

use crate::chat::server_of;
use crate::live::{self, ListChange, Listening, LiveList, LiveValue, Rows};
use crate::sidebar::{driver, millis};
use crate::threads::Provider;

/// What a row of the family is.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum FamilyKind {
    /// The chat this one was forked from.
    Parent,
    /// The chat whose agent started this one.
    ParentAgent,
    Fork,
    SideChat,
    /// Context went from one to the other.
    Transfer,
    Agent,
    /// A chat of its own that this one's agent started.
    Started,
    /// Several agents that follow a plan.
    Workflow,
    /// A step of the workflow above.
    Phase,
    /// An agent of the workflow above.
    Member,
}

/// The color of a row's dot.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum FamilyTone {
    Busy,
    Failed,
    Done,
    Quiet,
}

/// What the Stop of a row ends.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum FamilyStop {
    Agent,
    Workflow,
}

/// Where an agent works, when that differs from its chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FamilyPlace {
    /// "Project", "Branch" or "Worktree".
    pub label: String,
    pub value: String,
}

/// A chat or an agent that belongs to a chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FamilyRow {
    /// The same for as long as the row lives.
    pub key: String,
    /// How far it is indented.
    pub depth: u32,
    pub kind: FamilyKind,
    /// The chat a press opens; null when there is none.
    pub thread: Option<String>,
    /// The server of that chat, when it is not the one of the chat it belongs to.
    pub server: Option<SharedString>,
    /// The name of the other computer on which an agent works.
    pub computer: Option<String>,
    pub title: String,
    /// Whose agent it is.
    pub provider: Option<Provider>,
    /// "Running", "Done".
    pub status: String,
    pub tone: FamilyTone,
    /// "Needs approval" or "Needs input".
    pub attention: Option<String>,
    /// Since when it works, in epoch milliseconds.
    pub started: Option<f64>,
    /// Until when it worked; null while it does.
    pub ended: Option<f64>,
    /// Its answer comes from an earlier run of the workflow.
    pub cached: bool,
    pub updated: Option<f64>,
    /// How many agents it started itself.
    pub children: u32,
    /// The end of its work or its result, on one line.
    pub detail: Option<String>,
    pub branch: Option<String>,
    /// Which of the agents its program knows it is, such as "Explore".
    pub role: Option<String>,
    /// "3 tools · 45k tokens", as far as its program says so.
    pub usage: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub places: Vec<FamilyPlace>,
    /// For a workflow or a phase: what is below it shows.
    pub open: Option<bool>,
    /// For a phase: how many of its agents are done.
    pub settled: u32,
    /// For a phase: how many agents it has.
    pub members: u32,
    /// Null when it cannot be stopped from here.
    pub stops: Option<FamilyStop>,
}

/// Merges a fork back into the chat it came from.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FamilyMerge {
    /// The chat it came from.
    pub thread: String,
    /// Its title, when it is known here.
    pub title: Option<String>,
    /// A turn of the fork is complete, so it can be merged.
    pub ready: bool,
}

/// What belongs to a chat.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ChatFamily {
    /// The chat it came from and its forks.
    pub chats: Vec<FamilyRow>,
    /// Agents that work, wait or can go on.
    pub active: Vec<FamilyRow>,
    /// Agents that are done.
    pub previous: Vec<FamilyRow>,
    pub side_chats: Vec<FamilyRow>,
    /// How many agents work.
    pub running: u32,
    pub running_side_chats: u32,
    pub merge: Option<FamilyMerge>,
    /// The agent's process can be let go; the next message starts it again.
    pub can_disconnect: bool,
    /// The tab Subagents has something to show.
    pub has_agents: bool,
    /// The server has more about some rows: call `complete`.
    pub incomplete: bool,
}

/// The tab Subagents as a whole.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct AgentsSummary {
    /// "2 working · 5 done".
    pub text: String,
    /// How many agents there are.
    pub total: u32,
    /// The server has more about some rows: call `complete`.
    pub incomplete: bool,
}

fn count(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

impl FamilyRow {
    /// A row of a chat on the server `own`.
    fn new(row: &Row, own: &ServerKey) -> Self {
        let (kind, open, settled, members) = match row.kind {
            Kind::Chat(relation) => {
                let kind = match relation {
                    Relation::Parent => FamilyKind::Parent,
                    Relation::ParentAgent => FamilyKind::ParentAgent,
                    Relation::Fork => FamilyKind::Fork,
                    Relation::SideChat => FamilyKind::SideChat,
                    Relation::Transfer => FamilyKind::Transfer,
                    Relation::Agent => FamilyKind::Agent,
                    Relation::Started => FamilyKind::Started,
                };
                (kind, None, 0, 0)
            }
            Kind::Workflow { open } => (FamilyKind::Workflow, Some(open), 0, 0),
            Kind::Phase {
                open,
                settled,
                members,
            } => (
                FamilyKind::Phase,
                Some(open),
                count(settled),
                count(members),
            ),
            Kind::Member => (FamilyKind::Member, None, 0, 0),
        };
        Self {
            key: row.key.clone(),
            depth: count(row.depth),
            kind,
            thread: row.thread.as_deref().map(str::to_owned),
            server: row.away.as_ref().and_then(|away| {
                live::client().and_then(|client| server_of(&client, own, &away.environment))
            }),
            computer: row.away.as_ref().map(|away| away.label.clone()),
            title: row.title.clone(),
            provider: row.driver.as_deref().and_then(driver),
            status: row.status.to_owned(),
            tone: match row.tone {
                Tone::Busy => FamilyTone::Busy,
                Tone::Failed => FamilyTone::Failed,
                Tone::Done => FamilyTone::Done,
                Tone::Quiet => FamilyTone::Quiet,
            },
            attention: row.attention.map(str::to_owned),
            started: row.timing.map(|timing| millis(timing.started)),
            ended: row.timing.and_then(|timing| timing.ended).map(millis),
            cached: row.cached,
            updated: row.updated.map(millis),
            children: count(row.children),
            detail: row.detail.clone(),
            branch: row.branch.clone(),
            role: row.role.clone(),
            usage: row.usage.clone(),
            model: row.card.model.clone(),
            effort: row.card.effort.clone(),
            places: row
                .card
                .places
                .iter()
                .map(|(label, value)| FamilyPlace {
                    label: (*label).to_owned(),
                    value: value.clone(),
                })
                .collect(),
            open,
            settled,
            members,
            stops: row.stop.as_ref().map(|stop| match stop {
                StopTarget::Workflow { .. } => FamilyStop::Workflow,
                StopTarget::Chat { .. } | StopTarget::Agent { .. } => FamilyStop::Agent,
            }),
        }
    }
}

/// What the rows were made with besides the client's state, and what their commands need.
#[derive(Default)]
struct Held {
    unlisted: Unlisted,
    toggled: Toggled,
    missing: Missing,
    /// Chats of the family that the list had at the last look.
    listed: HashSet<Id>,
    /// Asking for what is missing failed; not again before the user says so.
    failed: bool,
    stops: HashMap<String, StopTarget>,
    merge: Option<family::MergeBack>,
}

/// Where the rows of one chat come from.
#[derive(Clone)]
struct Source {
    chat: ChatKey,
    held: Rc<RefCell<Held>>,
}

impl Source {
    fn new(server: String, thread: String) -> Self {
        Self {
            chat: ChatKey::new(ServerKey::new(server), thread),
            held: Rc::default(),
        }
    }

    /// Works something out of the server's state and of what was read besides.
    fn work<T: Default>(
        &self,
        client: &Client,
        out: impl Fn(
            &vanish_client::ServerSnapshot,
            &str,
            Option<&vanish_client::chat::ChatData>,
            &Unlisted,
            &Toggled,
        ) -> (T, Missing),
    ) -> T {
        let Some(server) = client.server(&self.chat.server) else {
            return T::default();
        };
        let chat = client.chat(&self.chat);
        let data = chat.as_ref().and_then(|chat| chat.data.as_deref());
        let mut held = self.held.borrow_mut();
        let (value, mut missing) = out(
            &server,
            &self.chat.thread,
            data,
            &held.unlisted,
            &held.toggled,
        );
        // A chat that left the list since the last look went on after its copy was read.
        let threads = &server.chats.threads;
        let listed: HashSet<Id> = held
            .unlisted
            .family
            .iter()
            .flat_map(HashMap::keys)
            .filter(|id| threads.contains_key(&***id))
            .cloned()
            .collect();
        let left = held.listed.iter().any(|id| !listed.contains(id));
        missing.family |= left || held.missing.family;
        held.listed = listed;
        held.missing = missing;
        value
    }

    fn related(&self, client: &Client) -> ChatFamily {
        let found = self.work(client, family::related);
        let mut held = self.held.borrow_mut();
        let sections = [
            &found.chats,
            &found.active,
            &found.previous,
            &found.side_chats,
        ];
        held.stops = stops(sections.into_iter().flatten());
        held.merge.clone_from(&found.merge);
        let own = &self.chat.server;
        let rows = |rows: &[Row]| rows.iter().map(|row| FamilyRow::new(row, own)).collect();
        ChatFamily {
            chats: rows(&found.chats),
            active: rows(&found.active),
            previous: rows(&found.previous),
            side_chats: rows(&found.side_chats),
            running: count(found.running),
            running_side_chats: count(found.running_side_chats),
            merge: found.merge.map(|merge| FamilyMerge {
                thread: merge.target.to_string(),
                title: merge.title,
                ready: merge.run.is_some(),
            }),
            can_disconnect: found.can_disconnect,
            has_agents: found.has_agents,
            incomplete: held.incomplete(),
        }
    }

    fn agents(&self, client: &Client) -> (Rows<Row>, AgentsSummary) {
        let found = self.work(client, family::agents);
        let mut held = self.held.borrow_mut();
        held.stops = stops(found.rows.iter());
        let summary = AgentsSummary {
            text: found.summary,
            total: count(found.total),
            incomplete: held.incomplete(),
        };
        let rows = found
            .rows
            .into_iter()
            .map(|row| (row.key.clone().into(), row))
            .collect();
        (rows, summary)
    }

    fn at_work(&self, client: &Client) -> AgentsAtWork {
        let found = self.work(client, family::working);
        self.held.borrow_mut().stops = stops(found.rows.iter());
        let own = &self.chat.server;
        AgentsAtWork {
            known: found.is_known,
            rows: (found.rows.iter())
                .map(|row| FamilyRow::new(row, own))
                .collect(),
        }
    }

    /// Asks the server for what the last look missed. True when something new is here.
    async fn complete(self) -> Result<bool, String> {
        let missing = std::mem::take(&mut self.held.borrow_mut().missing);
        if missing == Missing::default() {
            return Ok(false);
        }
        let answer = self.ask(&missing).await;
        let mut held = self.held.borrow_mut();
        held.failed = answer.is_err();
        if held.failed {
            // For when the user tries again.
            held.missing = missing;
        }
        let (family, titles) = answer?;
        if family.is_some() {
            held.unlisted.family = family;
        }
        held.unlisted.titles.extend(titles);
        Ok(true)
    }

    async fn ask(
        &self,
        missing: &Missing,
    ) -> Result<
        (
            Option<HashMap<Id, vanish_client::ThreadShell>>,
            Vec<(Id, Option<String>)>,
        ),
        String,
    > {
        let server = &self.chat.server;
        let family = if missing.family {
            let input: OrchestrationV2GetThreadFamilyInput =
                input(json!({ "threadId": &*self.chat.thread }))?;
            let family = live::command(|client| {
                client.call::<methods::GetThreadFamily>(server.clone(), &input)
            })
            .await?;
            Some(
                family
                    .threads
                    .into_iter()
                    .map(|thread| (Id::from(thread.id.as_str()), thread))
                    .collect(),
            )
        } else {
            None
        };
        let titles = if missing.titles.is_empty() {
            Vec::new()
        } else {
            let ids: Vec<&str> = missing.titles.iter().map(|id| &**id).collect();
            let input: OrchestrationV2GetThreadTitlesInput = input(json!({ "threadIds": ids }))?;
            let known = live::command(|client| {
                client.call::<methods::GetThreadTitles>(server.clone(), &input)
            })
            .await?;
            let known: HashMap<&str, &String> = known
                .iter()
                .map(|(id, title)| (id.as_str(), title))
                .collect();
            missing
                .titles
                .iter()
                .map(|id| (id.clone(), known.get(&**id).map(|title| (*title).clone())))
                .collect()
        };
        Ok((family, titles))
    }

    fn toggle(&self, key: String, open: bool) {
        self.held.borrow_mut().toggled.insert(key, open);
    }

    async fn stop(self, key: String) -> Result<(), String> {
        let target = self.held.borrow().stops.get(&key).cloned();
        match target {
            Some(target) => stop(self.chat.server, target).await,
            // It ended in the meantime.
            None => Ok(()),
        }
    }
}

impl Held {
    fn incomplete(&self) -> bool {
        !self.failed && self.missing != Missing::default()
    }
}

fn stops<'a>(rows: impl Iterator<Item = &'a Row>) -> HashMap<String, StopTarget> {
    rows.filter_map(|row| Some((row.key.clone(), row.stop.clone()?)))
        .collect()
}

fn input<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| error.to_string())
}

async fn dispatch(server: &ServerKey, command: Value) -> Result<(), String> {
    let command: OrchestrationV2Command = input(command)?;
    live::command(|client| client.call::<methods::DispatchCommand>(server.clone(), &command))
        .await
        .map(|_| ())
}

async fn stop_chat(server: ServerKey, thread: Id) -> Result<(), String> {
    let command = ThreadCommand::Interrupt { run: None };
    live::command(|client| client.thread_command(ChatKey { server, thread }, command))
        .await
        .map(|_| ())
}

async fn stop(server: ServerKey, target: StopTarget) -> Result<(), String> {
    match target {
        StopTarget::Chat { thread } => stop_chat(server, thread).await,
        StopTarget::Agent {
            thread,
            agent,
            run,
            child,
        } => {
            if let Some(run) = run {
                let stopped = dispatch(
                    &server,
                    json!({
                        "type": "subagent.stop",
                        "commandId": &*vanish_client::new_id(),
                        "threadId": &*thread,
                        "runId": &*run,
                        "subagentId": &*agent,
                    }),
                )
                .await;
                // The agent's own chat stops below, also when its parent lost track of it.
                if child.is_none() {
                    stopped?;
                }
            }
            match child {
                Some(child) => stop_chat(server, child).await,
                None => Ok(()),
            }
        }
        StopTarget::Workflow { thread, agent } => {
            let input: OrchestrationV2StopWorkflowInput =
                input(json!({ "threadId": &*thread, "subagentId": &*agent }))?;
            live::command(|client| client.call::<methods::StopWorkflow>(server, &input)).await
        }
    }
}

/// Whether a change can alter the rows of a chat's family.
fn touched(chat: &ChatKey, changes: &vanish_client::Changes) -> bool {
    live::client()
        .and_then(|client| client.server(&chat.server))
        .is_none_or(|server| family::touches_family(changes, &server, chat))
}

/// The chats and agents beside one chat.
#[class]
pub struct FamilyFeed {
    source: Source,
    state: Rc<LiveValue<ChatFamily>>,
    /// Keeps the chat's own data coming.
    _open: Listening,
}

#[class]
impl FamilyFeed {
    /// Follows a chat of a server.
    pub fn new(server: String, thread: String) -> Self {
        let source = Source::new(server, thread);
        let (chat, read) = (source.chat.clone(), source.clone());
        Self {
            state: Rc::new(LiveValue::new(
                move |changes| touched(&chat, changes),
                move |client| read.related(client),
            )),
            _open: live::open_chat(source.chat.clone(), |_, _| {}),
            source,
        }
    }

    /// What belongs to the chat.
    pub fn now(&self) -> ChatFamily {
        self.state.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<ChatFamily>) -> Stop {
        self.state.on_change(listener)
    }

    /// Reads what the server knows about rows that are `incomplete`.
    pub async fn complete(this: Instance<Self>) -> Result<(), String> {
        let (source, state) = this.with(|feed| (feed.source.clone(), Rc::clone(&feed.state)));
        let new = source.complete().await;
        state.refresh();
        new.map(|_| ())
    }

    /// Opens or closes what is below a workflow or a phase.
    pub fn toggle(&self, key: String, open: bool) {
        self.source.toggle(key, open);
        self.state.refresh();
    }

    /// Stops the agent or the workflow of a row.
    pub async fn stop(this: Instance<Self>, key: String) -> Result<(), String> {
        this.with(|feed| feed.source.clone()).stop(key).await
    }

    /// Gives what a fork found out to the chat it came from.
    pub async fn merge_back(this: Instance<Self>) -> Result<(), String> {
        let source = this.with(|feed| feed.source.clone());
        let merge = source.held.borrow().merge.clone();
        let (target, run) = merge
            .and_then(|merge| Some((merge.target, merge.run?)))
            .ok_or("Complete a run in this fork before merging it back.")?;
        dispatch(
            &source.chat.server,
            json!({
                "type": "thread.merge_back",
                "commandId": &*vanish_client::new_id(),
                "createdBy": "user",
                "creationSource": "web",
                "sourceThreadId": &*source.chat.thread,
                "targetThreadId": &*target,
                "sourcePoint": { "type": "run", "runId": &*run },
            }),
        )
        .await
    }

    /// Ends the processes of the chat's agent. The next message starts them again.
    pub async fn disconnect(this: Instance<Self>) -> Result<(), String> {
        detach(this.with(|feed| feed.source.chat.clone())).await
    }

    /// Lets the next message of a chat start its agent anew, with the skills, plugins and tools
    /// that are there now.
    pub async fn restart(server: String, thread: String) -> Result<(), String> {
        let chat = ChatKey::new(ServerKey::new(server), thread);
        detach(chat.clone()).await?;
        let Some(input) = live::client()
            .and_then(|client| client.server(&chat.server))
            .and_then(|server| {
                let shell = server.chats.threads.get(&chat.thread)?;
                let project = server.chats.projects.get(shell.project_id.as_str())?;
                let folder = shell.worktree_path.as_ref();
                Some(json!({
                    "instanceId": shell.provider_instance_id,
                    "cwd": folder.unwrap_or(&project.workspace_root),
                    "fresh": true,
                }))
            })
        else {
            return Ok(());
        };
        let input = serde_json::from_value(input).map_err(|error| error.to_string())?;
        live::command(|client| {
            client.call::<methods::ServerRefreshProviders>(chat.server.clone(), &input)
        })
        .await
        .map(drop)
    }
}

async fn detach(chat: ChatKey) -> Result<(), String> {
    let sessions: Vec<Id> = live::client()
        .and_then(|client| client.chat(&chat))
        .and_then(|chat| {
            Some(
                chat.data
                    .as_ref()?
                    .provider_sessions
                    .keys()
                    .cloned()
                    .collect(),
            )
        })
        .unwrap_or_default();
    for session in sessions {
        dispatch(
            &chat.server,
            json!({
                "type": "provider-session.detach",
                "commandId": &*vanish_client::new_id(),
                "threadId": &*chat.thread,
                "providerSessionId": &*session,
                "reason": "client-requested",
            }),
        )
        .await?;
    }
    Ok(())
}

/// The agents a chat started, for the tab Subagents.
#[class]
pub struct AgentsFeed {
    source: Source,
    rows: Rc<LiveList<Row>>,
    /// Made by the same look as the rows, right after them.
    summary: Rc<LiveValue<AgentsSummary>>,
    _open: Listening,
}

#[class]
impl AgentsFeed {
    /// Follows a chat of a server.
    pub fn new(server: String, thread: String) -> Self {
        let source = Source::new(server, thread);
        let made: Rc<RefCell<AgentsSummary>> = Rc::default();
        let (chat, read, written) = (source.chat.clone(), source.clone(), Rc::clone(&made));
        let rows = LiveList::new(
            move |changes| touched(&chat, changes),
            move |client| {
                let (rows, summary) = read.agents(client);
                *written.borrow_mut() = summary;
                rows
            },
        );
        // Parts hear a change in the order of their first look, so the rows come first.
        rows.keys();
        let chat = source.chat.clone();
        let summary = LiveValue::new(
            move |changes| touched(&chat, changes),
            move |_| made.borrow().clone(),
        );
        summary.now();
        Self {
            rows: Rc::new(rows),
            summary: Rc::new(summary),
            _open: live::open_chat(source.chat.clone(), |_, _| {}),
            source,
        }
    }

    /// The key of every row, from top to bottom.
    pub fn keys(&self) -> Vec<SharedString> {
        self.rows.keys()
    }

    /// One row, or null when it is gone.
    pub fn row(&self, key: String) -> Option<FamilyRow> {
        let own = &self.source.chat.server;
        self.rows.row(&key).map(|row| FamilyRow::new(&row, own))
    }

    /// Hears how the rows change.
    pub fn on_change(&self, #[args(change)] listener: Callback<ListChange>) -> Stop {
        self.rows.on_change(listener)
    }

    /// The tab as a whole.
    pub fn summary(&self) -> AgentsSummary {
        self.summary.now()
    }

    /// Hears every later summary.
    pub fn on_summary(&self, #[args(summary)] listener: Callback<AgentsSummary>) -> Stop {
        self.summary.on_change(listener)
    }

    /// Reads what the server knows about rows that are `incomplete`.
    pub async fn complete(this: Instance<Self>) -> Result<(), String> {
        let source = this.with(|feed| feed.source.clone());
        let new = source.complete().await;
        this.with(AgentsFeed::refresh);
        new.map(|_| ())
    }

    /// Opens or closes what is below a workflow or a phase.
    pub fn toggle(&self, key: String, open: bool) {
        self.source.toggle(key, open);
        self.refresh();
    }

    fn refresh(&self) {
        self.rows.refresh();
        self.summary.refresh();
    }

    /// Stops the agent or the workflow of a row.
    pub async fn stop(this: Instance<Self>, key: String) -> Result<(), String> {
        this.with(|feed| feed.source.clone()).stop(key).await
    }
}

/// The agents of a chat that work right now, those of agents and of workflows included.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct AgentsAtWork {
    /// The chat is read, so an agent that is not in `rows` does not work.
    pub known: bool,
    pub rows: Vec<FamilyRow>,
}

/// Follows who works for a chat, for the strip above its message field.
#[class]
pub struct AgentsAtWorkFeed {
    source: Source,
    state: Rc<LiveValue<AgentsAtWork>>,
    /// Keeps the chat's own data coming.
    _open: Listening,
}

#[class]
impl AgentsAtWorkFeed {
    /// Follows a chat of a server.
    pub fn new(server: String, thread: String) -> Self {
        let source = Source::new(server, thread);
        let (chat, read) = (source.chat.clone(), source.clone());
        Self {
            state: Rc::new(LiveValue::new(
                move |changes| touched(&chat, changes),
                move |client| read.at_work(client),
            )),
            _open: live::open_chat(source.chat.clone(), |_, _| {}),
            source,
        }
    }

    /// Who works.
    pub fn now(&self) -> AgentsAtWork {
        self.state.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<AgentsAtWork>) -> Stop {
        self.state.on_change(listener)
    }

    /// Stops the agent or the workflow of a row.
    pub async fn stop(this: Instance<Self>, key: String) -> Result<(), String> {
        this.with(|feed| feed.source.clone()).stop(key).await
    }
}

/// A chat that belongs to another one, as the tab with it shows it.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SideThread {
    /// As the chat it belongs to would list it.
    pub row: FamilyRow,
    /// The chat it belongs to.
    pub parent: String,
    /// Somebody wrote in it.
    pub used: bool,
}

/// What the feed of a side thread holds besides its value.
#[derive(Default)]
struct Belonging {
    /// Open here, so that its agents are known.
    parent: Option<ChatKey>,
    stop: Option<StopTarget>,
}

impl Drop for Belonging {
    fn drop(&mut self) {
        if let (Some(client), Some(parent)) = (live::client(), self.parent.take()) {
            client.close_chat(parent);
        }
    }
}

fn side_thread(client: &Client, chat: &ChatKey, held: &RefCell<Belonging>) -> Option<SideThread> {
    let server = client.server(&chat.server)?;
    let data = |key: &ChatKey| client.chat(key).and_then(|chat| chat.data.clone());
    let mut held = held.borrow_mut();
    let parent = held.parent.as_ref().and_then(data);
    let subject = family::subject(
        &server,
        &chat.thread,
        data(chat).as_deref(),
        parent.as_deref(),
    )?;
    if held.parent.is_none() {
        let parent = ChatKey {
            server: chat.server.clone(),
            thread: subject.parent.clone(),
        };
        if client.open_chat(parent.clone()) {
            held.parent = Some(parent);
        }
    }
    held.stop = subject.row.stop.clone();
    Some(SideThread {
        row: FamilyRow::new(&subject.row, &chat.server),
        parent: subject.parent.to_string(),
        used: subject.used,
    })
}

/// Follows what a chat is to the one it belongs to.
#[class]
pub struct SideThreadFeed {
    server: ServerKey,
    state: LiveValue<Option<SideThread>>,
    held: Rc<RefCell<Belonging>>,
    /// Keeps the chat's own data coming.
    _open: Listening,
}

#[class]
impl SideThreadFeed {
    /// Follows a chat of a server.
    pub fn new(server: String, thread: String) -> Self {
        let chat = ChatKey::new(ServerKey::new(server), thread);
        let held: Rc<RefCell<Belonging>> = Rc::default();
        let (touching, parent) = (chat.clone(), Rc::clone(&held));
        let (read, belonging) = (chat.clone(), Rc::clone(&held));
        Self {
            server: chat.server.clone(),
            state: LiveValue::new(
                move |changes| {
                    let held = parent.borrow();
                    touched(&touching, changes)
                        || held
                            .parent
                            .as_ref()
                            .is_some_and(|key| touched(key, changes))
                },
                move |client| side_thread(client, &read, &belonging),
            ),
            held,
            _open: live::open_chat(chat, |_, _| {}),
        }
    }

    /// Null for a chat that belongs to no other.
    pub fn now(&self) -> Option<SideThread> {
        self.state.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<Option<SideThread>>) -> Stop {
        self.state.on_change(listener)
    }

    /// Stops the agent or its workflow.
    pub async fn stop(this: Instance<Self>) -> Result<(), String> {
        let (server, target) =
            this.with(|feed| (feed.server.clone(), feed.held.borrow().stop.clone()));
        match target {
            Some(target) => stop(server, target).await,
            // It ended in the meantime.
            None => Ok(()),
        }
    }
}
