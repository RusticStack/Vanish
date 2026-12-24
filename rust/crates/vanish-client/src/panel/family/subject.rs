//! What the tab of a side chat or of an agent's chat shows around its messages.

use vanish_contracts::{
    ModelSelection, OrchestrationV2AppThreadLineage as Lineage,
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2CreationSource as CreationSource, OrchestrationV2TurnItemStatus as Status,
};

use super::card::{Around, Asked};
use super::progress::{Progress, Turns, chat_word, label, latest_by_chat, tone};
use super::stop::stop;
use super::text::agent_title;
use super::{Kind, Relation, Row, Subject, is_parked};
use crate::ServerSnapshot;
use crate::chat::ChatData;

/// What the list and an open chat both know of a chat.
struct About<'a> {
    lineage: &'a Lineage,
    source: CreationSource,
    title: &'a str,
    selection: &'a ModelSelection,
}

/// What the agent program of a chat says it runs with.
fn reported(chat: &ChatData) -> Option<&ModelSelection> {
    let id = chat.thread.active_provider_thread_id.as_ref()?;
    let session = chat.provider_threads.get(id.as_str())?;
    session.native_metadata.as_ref()?.model_selection.as_ref()
}

/// A chat beside the `parent` it belongs to; `None` unless it is a side chat or an agent's.
#[must_use]
pub fn subject(
    server: &ServerSnapshot,
    thread: &str,
    chat: Option<&ChatData>,
    parent: Option<&ChatData>,
) -> Option<Subject> {
    let threads = &server.chats.threads;
    let listed = threads.get(thread).map(|chat| &**chat);
    let about = match (listed, chat) {
        (Some(chat), _) => About {
            lineage: &chat.lineage,
            source: chat.creation_source,
            title: &chat.title,
            selection: &chat.model_selection,
        },
        (None, chat) => {
            let chat = &chat?.thread;
            About {
                lineage: &chat.lineage,
                source: chat.creation_source,
                title: &chat.title,
                selection: &chat.model_selection,
            }
        }
    };
    let above = about.lineage.parent_thread_id.as_ref()?.as_str();
    let is_side_chat = about.lineage.side_chat == Some(true);
    let is_agent = about.lineage.relationship_to_parent == Some(Relationship::Subagent);
    if above == thread || !(is_side_chat || is_agent) {
        return None;
    }
    let is_native = about.source == CreationSource::Provider;
    let turns = listed.map(Turns::listed);
    let turns = turns.or_else(|| chat.map(Turns::opened));
    let around = Around::new(server, above, parent);
    let account = about.selection.instance_id.as_str();
    let key = format!("thread:{thread}");
    let row = if is_side_chat {
        let status = turns.map_or(Status::Idle, |turns| turns.status).as_str();
        let status = listed.map_or(status, chat_word);
        let kind = Kind::Chat(Relation::SideChat);
        Row {
            driver: around.driver(account).map(str::to_owned),
            status: label(status),
            tone: tone(status),
            ..Row::new(key, 0, kind, about.title.to_owned())
        }
    } else {
        let tasks = parent
            .into_iter()
            .flat_map(|parent| parent.subagents.values());
        let latest = latest_by_chat(tasks.map(|agent| &**agent));
        let agent = latest.get(thread).copied();
        let progress = match agent {
            Some(agent) => Progress::after(agent, turns),
            None => turns.map_or(Progress::IDLE, Progress::of_turns),
        };
        let driver = agent.map(|agent| agent.driver.as_str());
        let asked = Asked {
            model: None,
            selection: Some(about.selection),
            reported: chat.and_then(reported),
            account,
        };
        let is_waiting = progress.status == Status::Idle && agent.is_some_and(is_parked);
        let status = if is_waiting {
            Status::Waiting
        } else {
            progress.status
        };
        let kind = Kind::Chat(Relation::Agent);
        Row {
            driver: around.driver(account).or(driver).map(str::to_owned),
            status: label(status.as_str()),
            tone: tone(progress.status.as_str()),
            timing: progress.timing(),
            card: around.card(asked, listed),
            stop: stop(agent, (!is_native).then_some(thread), progress.status),
            ..Row::new(key, 0, kind, agent_title(about.title))
        }
    };
    let listed_parent = threads.get(above).map(|parent| parent.title.clone());
    Some(Subject {
        row: Row {
            thread: Some(thread.into()),
            account: Some(account.to_owned()),
            ..row
        },
        read_only: is_agent && !is_side_chat && is_native,
        parent: above.into(),
        parent_title: listed_parent.or_else(|| Some(parent?.thread.title.clone())),
        used: listed.is_some_and(|chat| chat.latest_user_message_at.is_some()),
    })
}
