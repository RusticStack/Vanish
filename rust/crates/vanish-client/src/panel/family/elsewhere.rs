//! The agents that work for a chat on another computer. Their chats are not on this server, so the
//! tasks of the chat say all there is to a row.

use indexmap::IndexMap;
use vanish_contracts::OrchestrationV2RunStatus as RunStatus;

use super::card::Around;
use super::progress::{Progress, is_active, label, tone};
use super::text::{agent_title, compact, detail_preview, prompt_title};
use super::{Away, Kind, Relation, Row};
use crate::chat::{ChatData, Subagent};

/// The task that stands for each chat over there: the one that works, or the newest.
pub(super) fn elsewhere(chat: Option<&ChatData>) -> Vec<&Subagent> {
    let Some(chat) = chat else {
        return Vec::new();
    };
    let is_undone = |agent: &Subagent| {
        let run = agent.run_id.as_ref();
        run.and_then(|run| chat.runs.get(run.as_str()))
            .is_some_and(|run| run.status == RunStatus::RolledBack)
    };
    let order = |agent: &Subagent| {
        let since = agent.started_at.unwrap_or(agent.updated_at);
        (is_active(agent.status), since.epoch_millis())
    };
    let mut latest: IndexMap<(&str, &str), &Subagent> = IndexMap::new();
    for agent in chat.subagents.values().filter(|agent| !is_undone(agent)) {
        let Some(there) = &agent.remote_child else {
            continue;
        };
        let key = (there.environment_id.as_str(), there.thread_id.as_str());
        let held = latest.entry(key).or_insert(agent);
        if order(agent) >= order(held) {
            *held = agent;
        }
    }
    latest.into_values().collect()
}

pub(super) fn row(agent: &Subagent, around: &Around) -> Option<Row> {
    let there = agent.remote_child.as_ref()?;
    let progress = Progress::new(agent, None);
    let account = agent.provider_instance_id.as_str();
    let title = agent.title.as_deref().filter(|title| !title.is_empty());
    let title = title.map_or_else(|| prompt_title(&agent.prompt), Into::into);
    let detail = detail_preview(progress.status, progress.result, progress.doing);
    let is_working = is_active(progress.status);
    let mut row = Row {
        thread: Some(there.thread_id.as_str().into()),
        account: Some(account.to_owned()),
        driver: around.driver(account).map(str::to_owned),
        status: label(progress.status.as_str()),
        tone: tone(progress.status.as_str()),
        timing: progress.timing(),
        updated: (!is_working).then(|| progress.ended.unwrap_or(progress.updated)),
        detail: detail.and_then(|detail| compact(&detail)),
        away: Some(Away {
            environment: there.environment_id.as_str().to_owned(),
            label: there.label.clone(),
        }),
        ..Row::new(
            format!("remote:{}:{}", there.environment_id, there.thread_id),
            0,
            Kind::Chat(Relation::Agent),
            agent_title(&title),
        )
    };
    row.card.places.push(("Computer", there.label.clone()));
    Some(row)
}
