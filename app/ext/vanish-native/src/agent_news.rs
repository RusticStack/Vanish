//! What there is to say about the programs of the agents outside the settings: an update that
//! runs, ended or is due.

use std::cell::OnceCell;

use nsh_core::prelude::*;
use vanish_client::accounts;
use vanish_client::contracts::{DateTimeUtc, ServerProvider, ServerProviderUpdateStatus as Status};
use vanish_client::{Changes, Client, ServerSnapshot};

use crate::live::LiveValue;
use crate::sidebar::{driver, now};
use crate::threads::Provider;

/// What is new about a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum AgentNewsKind {
    /// An update runs or waits its turn.
    Updating,
    /// The update went wrong.
    Failed,
    /// The update ran and the program is as old as before.
    Unchanged,
    /// The update is done.
    Updated,
    /// The present version does not work with Vanish.
    Required,
    /// There is a newer version.
    Available,
}

/// One thing that is new about a program.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct AgentNews {
    /// The same for as long as it says the same.
    pub key: String,
    /// The program on its server, the same in all news about it.
    pub about: String,
    pub kind: AgentNewsKind,
    pub provider: Provider,
    /// The server's name; null when there is only one.
    pub server_label: Option<String>,
    /// The version to go to.
    pub version: Option<String>,
    /// What the server says about it.
    pub message: Option<String>,
}

thread_local! {
    /// When the app looked for the first time. What ended before is old news.
    static SINCE: OnceCell<String> = const { OnceCell::new() };
    static NEWS: LiveValue<Vec<AgentNews>> = LiveValue::new(
        |changes: &Changes| {
            changes.server_list || changes.servers.values().any(|server| server.config)
        },
        news,
    );
}

fn is_new(ended: Option<&str>) -> bool {
    let first_look = || {
        DateTimeUtc::from_epoch_millis(now())
            .map(|now| now.to_string())
            .unwrap_or_default()
    };
    SINCE.with(|since| ended.is_some_and(|ended| ended >= since.get_or_init(first_look).as_str()))
}

struct Found {
    kind: AgentNewsKind,
    /// Tells it from the same news about another update.
    mark: String,
    version: Option<String>,
    message: Option<String>,
}

fn about(found: &ServerProvider) -> Vec<Found> {
    let state = found.update_state.as_ref();
    let ended = state.and_then(|state| {
        let kind = match state.status {
            Status::Queued | Status::Running => AgentNewsKind::Updating,
            Status::Failed => AgentNewsKind::Failed,
            Status::Unchanged => AgentNewsKind::Unchanged,
            Status::Succeeded => AgentNewsKind::Updated,
            Status::Idle => return None,
        };
        let ended = state.finished_at.as_deref();
        (kind == AgentNewsKind::Updating || is_new(ended)).then(|| Found {
            kind,
            mark: ended.unwrap_or_default().to_owned(),
            version: None,
            message: state.message.clone(),
        })
    });
    let runs = ended
        .as_ref()
        .is_some_and(|news| news.kind == AgentNewsKind::Updating);
    let due = accounts::update(found).filter(|_| !runs).map(|due| Found {
        kind: if due.required {
            AgentNewsKind::Required
        } else {
            AgentNewsKind::Available
        },
        mark: due.version.clone().unwrap_or_default(),
        version: due.version,
        message: due.message,
    });
    ended.into_iter().chain(due).collect()
}

fn news(client: &Client) -> Vec<AgentNews> {
    let servers = client.servers();
    let several = servers.len() > 1;
    let mut all: Vec<AgentNews> = Vec::new();
    for server in &servers {
        let ServerSnapshot { key, config, .. } = &**server;
        let providers = config.iter().flat_map(|config| &config.providers);
        for found in providers.filter(|found| found.enabled && found.installed) {
            let Some(provider) = driver(found.driver.as_str()) else {
                continue;
            };
            let program = format!("{key}/{}", found.driver.as_str());
            for news in about(found) {
                let key = format!("{program}/{:?}/{}", news.kind, news.mark);
                // Accounts of one vendor share its program.
                if all.iter().any(|known| known.key == key) {
                    continue;
                }
                all.push(AgentNews {
                    key,
                    about: program.clone(),
                    kind: news.kind,
                    provider,
                    server_label: several.then(|| server.label.clone()),
                    version: news.version,
                    message: news.message,
                });
            }
        }
    }
    all.sort_by_key(|news| news.kind as u8);
    all
}

/// The news about the programs of all servers.
#[module]
pub struct AgentProgramNews;

#[module]
impl AgentProgramNews {
    /// What matters most first.
    pub fn now() -> Vec<AgentNews> {
        NEWS.with(LiveValue::now)
    }

    /// Hears every later state.
    pub fn on_change(#[args(news)] listener: Callback<Vec<AgentNews>>) -> Stop {
        NEWS.with(|news| news.on_change(listener))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn an_update_that_ended_before_the_first_look_is_old_news() {
        assert!(!is_new(Some("2020-01-01T00:00:00.000Z")));
        assert!(is_new(Some("2999-01-01T00:00:00.000Z")));
        assert!(!is_new(None));
    }
}
