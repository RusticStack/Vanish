//! The tab Subagents: every agent below a chat, with those that agents started themselves.

use std::collections::HashMap;

use vanish_contracts::{
    ModelSelection, OrchestrationV2CreationSource as CreationSource,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role,
    OrchestrationV2PendingBackgroundTask as Task,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind,
    OrchestrationV2SubagentOrigin as Origin, OrchestrationV2TurnItemStatus as Status,
};

use super::card::{Around, Asked};
use super::elsewhere::{self, elsewhere};
use super::progress::{
    Kept, chat_status, is_active, is_agent_chat, is_settled, is_streaming, label, tone, touched,
};
use super::started;
use super::stop::{own_chat, stop};
use super::text::{agent_title, card_detail, compact, detail_preview, prompt_title, used};
use super::tree::{Chats, Node, Tree, focused_run, sort};
use super::workflow::{Below, Member, Workflow};
use super::{Agents, Kind, Missing, Relation, Row, Toggled, Tone, Unlisted, Working};
use crate::chat::ChatData;
use crate::{ServerSnapshot, ThreadShell};

/// What an agent asks the user. The agent program's own agents ask in the chat above.
pub(super) fn request(chat: &ThreadShell) -> Option<&'static str> {
    if chat.creation_source == CreationSource::Provider {
        return None;
    }
    let open = chat.pending_runtime_request.as_ref().filter(|request| {
        // A card with a link still asks after the turn that made it.
        request.user_only == Some(true) || is_streaming(chat)
    });
    let waits = || {
        let mut tasks = chat.pending_background_tasks.iter();
        tasks.any(|task| match task {
            Task::Subagent(task) => task.needs_user_action.is_some(),
            Task::BackgroundTask(task) => task.needs_user_action.is_some(),
            Task::Command(task) => task.needs_user_action.is_some(),
            Task::Monitor(task) => task.needs_user_action.is_some(),
        })
    };
    match open.map(|request| request.kind) {
        Some(RequestKind::UserInput) => Some("Needs input"),
        Some(RequestKind::AuthRefresh) | None => waits().then_some("Needs input"),
        Some(_) => Some("Needs approval"),
    }
}

/// What a member of a workflow is doing or found out.
fn member_detail(member: &Member) -> Option<String> {
    let result = member.result().filter(|_| is_settled(member.status));
    card_detail(result.or(member.task())?)
}

/// Makes the rows of the tree.
struct Rows<'a, 'b> {
    tree: &'b Tree<'a>,
    /// What the members of workflows started, by the member's chat.
    below_members: &'b HashMap<&'a str, Vec<Node<'a>>>,
    around: Around<'a>,
    toggled: &'b Toggled,
}

impl<'a> Rows<'a, '_> {
    fn title(&self, node: &Node) -> String {
        let written = |text: Option<&'_ str>| {
            let text = text?.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        let workflow = self.tree.workflow(node).and_then(|workflow| workflow.name);
        let prompt = || {
            let prompt = node.agent.map(|agent| agent.prompt.as_str())?;
            (!prompt.trim().is_empty()).then(|| prompt_title(prompt).into_owned())
        };
        let title = written(workflow)
            .or_else(|| written(node.shell.map(|chat| chat.title.as_str())))
            .or_else(|| written(node.agent.and_then(|agent| agent.title.as_deref())))
            .or_else(prompt);
        title.map_or_else(|| "Subagent".to_owned(), |title| agent_title(&title))
    }

    fn show(&self, node: &Node<'a>, depth: usize, rows: &mut Vec<Row>) {
        let workflow = self.tree.workflow(node);
        let open = self.toggled.get(&node.key).copied().unwrap_or(node.is_busy);
        let kind = if workflow.is_some() {
            Kind::Workflow { open }
        } else {
            Kind::Chat(Relation::Agent)
        };
        let mut row = self.row(node, depth, kind);
        row.title = self.title(node);
        let (account, driver) = (row.account.clone(), row.driver.clone());
        rows.push(row);
        if let (true, Some(workflow), Some(agent), Some(account)) =
            (open, workflow, node.agent, &account)
        {
            let below = Below {
                around: &self.around,
                toggled: self.toggled,
                key: &node.key,
                agent,
                account,
                driver: driver.as_deref(),
                depth: depth + 1,
                detail: member_detail,
            };
            workflow.show(&below, rows, |member, rows| {
                let chat = member.chat();
                let started = chat.and_then(|chat| self.below_members.get(chat));
                for node in started.into_iter().flatten() {
                    self.show(node, depth + 2, rows);
                }
            });
        }
        for child in &node.children {
            self.show(child, depth + 1, rows);
        }
    }

    fn row(&self, node: &Node<'a>, depth: usize, kind: Kind) -> Row {
        let Node {
            agent,
            shell,
            progress,
            ..
        } = node;
        let of_shell = shell.map(|chat| &chat.model_selection);
        let selection: Option<&ModelSelection> = agent.and_then(|agent| match agent.origin {
            Origin::AppOwned => of_shell,
            Origin::ProviderNative => agent.model_selection.as_ref(),
        });
        let account = selection
            .map(|selection| selection.instance_id.as_str())
            .or_else(|| agent.map(|agent| agent.provider_instance_id.as_str()))
            .or_else(|| shell.map(|chat| chat.provider_instance_id.as_str()));
        let driver = account
            .and_then(|account| self.around.driver(account))
            .or_else(|| agent.map(|agent| agent.driver.as_str()));
        let model = agent.and_then(|agent| agent.model.as_deref());
        let model = model.filter(|model| !model.is_empty());
        let mut card = account.map_or_else(Default::default, |account| {
            let asked = Asked {
                model,
                selection: selection.or(of_shell.filter(|_| model.is_none())),
                account,
            };
            self.around.card(asked, shell.filter(|_| agent.is_some()))
        });
        if selection.is_none() {
            card.effort = None;
        }
        let said = || {
            // While it works its last message grows with every bit of text.
            let chat = shell.filter(|chat| !is_streaming(chat))?;
            let message = chat.latest_visible_message.as_ref()?;
            (message.role == Role::Assistant).then(|| message.text.clone())
        };
        let detail = detail_preview(progress.status, progress.result, progress.doing).or_else(said);
        let updated = shell.map_or(progress.ended.unwrap_or(progress.updated), touched);
        Row {
            thread: node.chat.map(Into::into),
            account: account.map(str::to_owned),
            driver: driver.map(str::to_owned),
            status: label(progress.status.as_str()),
            tone: tone(progress.status.as_str()),
            attention: shell.and_then(request),
            timing: progress.timing(),
            updated: (!is_active(progress.status)).then_some(updated),
            children: node.children.len(),
            detail: detail.and_then(|detail| compact(&detail)),
            branch: shell
                .and_then(|chat| self.around.other_branch(chat))
                .map(str::to_owned),
            role: agent.and_then(|agent| agent.agent_type.clone()),
            usage: agent.and_then(used),
            card,
            stop: stop(*agent, shell.and_then(own_chat), progress.status),
            ..Row::new(node.key.clone(), depth, kind, String::new())
        }
    }
}

/// "2 working · 5 done".
fn summary(statuses: &[Status]) -> String {
    let count = |of: &[Status]| statuses.iter().filter(|status| of.contains(status)).count();
    let counts = [
        (
            count(&[Status::Pending, Status::Running, Status::Waiting]),
            "working",
        ),
        (count(&[Status::Completed]), "done"),
        (count(&[Status::Failed]), "failed"),
        (count(&[Status::Cancelled, Status::Interrupted]), "stopped"),
        (count(&[Status::Idle]), "idle"),
    ];
    let shown = counts.iter().filter(|(count, _)| *count > 0);
    let parts: Vec<String> = shown
        .map(|(count, word)| format!("{count} {word}"))
        .collect();
    parts.join(" · ")
}

/// The rows of the tab Subagents, and what must be read for them.
///
/// A workflow starts open when it works at the time of the call. To keep it as it was when its row
/// first showed, put its `open` into `toggled` then.
#[must_use]
pub fn agents(
    server: &ServerSnapshot,
    thread: &str,
    chat: Option<&ChatData>,
    unlisted: &Unlisted,
    toggled: &Toggled,
) -> (Agents, Missing) {
    let kept = Kept::new(chat);
    let chats = Chats::new(server, thread, unlisted);
    let missing = Missing {
        // Agents of agents can be missing without a trace here.
        family: unlisted.family.is_none(),
        titles: Vec::new(),
    };
    let focus = chat.and_then(|chat| focused_run(chat, &kept.agents));
    let mut tree = Tree::new(chats, &kept, unlisted.family.is_some());
    let mut roots: Vec<Node> = Vec::new();
    for index in tree.claims(focus) {
        roots.extend(tree.place(index));
    }

    let mut members: Vec<&str> = Vec::new();
    for root in &roots {
        root.walk(&mut |node| {
            let workflow = tree.workflow(node).into_iter();
            members.extend(
                workflow
                    .flat_map(Workflow::members)
                    .filter_map(Member::chat),
            );
        });
    }
    let mut below_members: HashMap<&str, Vec<Node>> = HashMap::new();
    for member in members {
        let mut nodes = tree.grow_below(member);
        if !nodes.is_empty() {
            sort(&mut nodes);
            below_members.insert(member, nodes);
        }
    }
    for root in &mut roots {
        root.is_busy |= tree.workflow(root).is_some_and(|workflow| {
            tree.has_busy_member(workflow)
                || workflow.members().any(|member| {
                    let nodes = member.chat().and_then(|chat| below_members.get(chat));
                    nodes.is_some_and(|nodes| nodes.iter().any(|node| node.is_busy))
                })
        });
    }
    sort(&mut roots);

    let mut statuses = Vec::new();
    for node in roots.iter().chain(below_members.values().flatten()) {
        node.walk(&mut |node| {
            let status = node.progress.status;
            let workflow = tree.workflow(node).filter(|_| !is_active(status));
            let goes_on = workflow.is_some_and(|workflow| tree.has_busy_member(workflow));
            statuses.push(if goes_on { Status::Running } else { status });
        });
    }
    let show = Rows {
        tree: &tree,
        below_members: &below_members,
        around: Around::new(server, thread, chat),
        toggled,
    };
    let mut rows = Vec::new();
    let (busy, resting): (Vec<_>, Vec<_>) = roots.iter().partition(|root| root.is_busy);
    let (working, done): (Vec<_>, Vec<_>) = elsewhere(chat)
        .into_iter()
        .partition(|agent| is_active(agent.status));
    for (here, there) in [(busy, working), (resting, done)] {
        for root in here {
            show.show(root, 0, &mut rows);
        }
        statuses.extend(there.iter().map(|agent| agent.status));
        rows.extend(
            there
                .into_iter()
                .filter_map(|agent| elsewhere::row(agent, &show.around)),
        );
    }
    let agents = Agents {
        rows,
        summary: summary(&statuses),
        total: statuses.len(),
    };
    (agents, missing)
}

/// The agents of a chat that work right now, those of agents and of workflows included, and the
/// chats its agent started.
#[must_use]
pub fn working(
    server: &ServerSnapshot,
    thread: &str,
    chat: Option<&ChatData>,
    unlisted: &Unlisted,
    toggled: &Toggled,
) -> (Working, Missing) {
    let Some(data) = chat else {
        return Default::default();
    };
    let root = data.thread.lineage.root_thread_id.as_str();
    // Most of the time nothing works, and the rows of a long chat need not be made to say so.
    let is_any = data.subagents.values().any(|agent| is_active(agent.status))
        || server.chats.threads.values().any(|other| {
            other.lineage.root_thread_id.as_str() == root
                && is_agent_chat(other)
                && is_active(chat_status(other))
        });
    let mut rows = Vec::new();
    if is_any {
        let (agents, _) = agents(server, thread, chat, unlisted, toggled);
        rows = agents.rows;
        // A member that waits for its turn does nothing yet.
        rows.retain(|row| match row.kind {
            Kind::Phase { .. } => false,
            Kind::Member => row.tone == Tone::Busy && row.timing.is_some(),
            _ => row.tone == Tone::Busy,
        });
        // An agent whose parent is done moves up to its place.
        let mut most = 0;
        for row in &mut rows {
            row.depth = row.depth.min(most);
            most = row.depth + 1;
        }
    }
    let around = Around::new(server, thread, chat);
    let started = started::working(server, thread);
    rows.extend(started.into_iter().map(|chat| started::row(chat, &around)));
    let working = Working {
        is_known: true,
        rows,
    };
    // An agent that works is in the list or in the chat, so nothing has to be read.
    (working, Missing::default())
}
