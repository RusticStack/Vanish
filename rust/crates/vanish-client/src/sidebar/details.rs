//! The hover card of a thread (`SidebarThreadTooltip`).

use crate::contracts::{OrchestrationV2ProviderFailureClass as FailureClass, ServerProvider};
use crate::{ChatKey, Id, ServerConfig, ServerSnapshot};

use super::list::account;
use super::model::{ProjectGrouping, ProjectKey, PullRequestState};
use super::model_name::{model_name, model_name_from_slug};
use super::projects::Directory;
use super::pull_requests;
use super::world::World;

#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub title: String,
    /// None for a chat without a project.
    pub project: Option<ProjectKey>,
    pub project_title: Option<String>,
    pub server_label: String,
    pub this_machine: bool,
    pub branch: Option<String>,
    /// The last folder of its worktree's path.
    pub worktree: Option<String>,
    /// What it runs on. None while the server does not list that account.
    pub agent: Option<Agent>,
    /// The accounts it was handed off from, oldest first.
    pub earlier: Vec<String>,
    pub problem: Option<Problem>,
    /// Its pull requests in the order they were linked.
    pub pull_requests: Vec<LinkedPullRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub account: Id,
    /// The agent program: `claudeAgent`, `codex` or `antigravity`.
    pub driver: String,
    pub model: String,
    /// The account's name, when there are several of its kind or it has a color.
    pub name: Option<String>,
    /// `#rrggbb`
    pub color: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    UsageLimit,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkedPullRequest {
    /// `owner/name`
    pub repository: String,
    pub number: u64,
    pub url: String,
    /// None until the server has read it.
    pub title: Option<String>,
    /// None until the server has read it.
    pub state: Option<PullRequestState>,
}

/// The hover card of a chat; None when the chat is gone.
#[must_use]
pub fn details(
    servers: &[ServerSnapshot],
    chat: &ChatKey,
    grouping: &ProjectGrouping,
) -> Option<Details> {
    let world = World::new(servers);
    let thread = &world.threads[world.find(chat)?];
    let shell = thread.shell;
    let server = &servers[thread.server];
    let directory = Directory::new(servers, &std::collections::BTreeSet::new(), grouping);
    let place = directory.place(thread);
    let group = place
        .and_then(|place| directory.group_at(place))
        .map(|group| &directory.groups[group]);
    let config = server.config.as_deref();
    let account = account(thread);
    Some(Details {
        title: shell.title.clone(),
        project: group
            .filter(|group| !group.scratch)
            .map(|group| group.key.clone()),
        project_title: place
            .and_then(|place| directory.title_at(place))
            .map(|title| title.to_string()),
        server_label: server.label.clone(),
        this_machine: server.this_machine,
        branch: shell.branch.clone().filter(|branch| !branch.is_empty()),
        worktree: shell
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(|path| last_folder(path).to_owned()),
        agent: config.and_then(|config| agent(config, account, &shell.model_selection.model)),
        earlier: shell
            .provider_instance_history
            .iter()
            .map(|earlier| earlier.as_str())
            .filter(|earlier| *earlier != account)
            .map(|earlier| {
                let provider = config.and_then(|config| provider(config, earlier));
                provider.map_or_else(|| earlier.to_owned(), account_name)
            })
            .collect(),
        problem: (thread.runtime.is_some() && shell.last_error.as_ref().is_some_and(has_text))
            .then(|| match shell.last_error_class.flatten() {
                Some(FailureClass::UsageLimit) => Problem::UsageLimit,
                _ => Problem::Error,
            }),
        pull_requests: pull_requests::visible(shell)
            .map(|link| LinkedPullRequest {
                repository: link.repository.clone(),
                number: link.number,
                url: link.url.clone(),
                title: link
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.title.clone()),
                state: link
                    .snapshot
                    .as_ref()
                    .map(|snapshot| pull_requests::state_of(Some(snapshot))),
            })
            .collect(),
    })
}

fn has_text(text: &Option<String>) -> bool {
    text.as_ref().is_some_and(|text| !text.is_empty())
}

fn last_folder(path: &str) -> &str {
    let is_separator = |mark| matches!(mark, '/' | '\\');
    path.trim_end_matches(is_separator)
        .rsplit(is_separator)
        .next()
        .map(str::trim)
        .filter(|folder| !folder.is_empty())
        .unwrap_or(path)
}

fn provider<'a>(config: &'a ServerConfig, account: &str) -> Option<&'a ServerProvider> {
    config
        .providers
        .iter()
        .find(|provider| provider.instance_id.as_str() == account)
}

fn agent(config: &ServerConfig, account: &str, model: &str) -> Option<Agent> {
    let provider = provider(config, account)?;
    let color = provider
        .accent_color
        .as_deref()
        .map(str::trim)
        .filter(|color| is_color(color));
    // A thread on a switched-off account still has to be told apart from the others.
    let siblings = config
        .providers
        .iter()
        .filter(|other| other.driver == provider.driver && (!provider.enabled || other.enabled));
    let is_named = color.is_some() || siblings.count() > 1;
    Some(Agent {
        account: account.into(),
        driver: provider.driver.as_str().to_owned(),
        model: provider
            .models
            .iter()
            .find(|known| known.slug == model)
            .map_or_else(
                || model_name_from_slug(model),
                |known| model_name(known, provider.driver.as_str()),
            ),
        name: is_named.then(|| account_name(provider)),
        color: color.map(str::to_owned),
    })
}

fn is_color(color: &str) -> bool {
    color.strip_prefix('#').is_some_and(|digits| {
        digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit())
    })
}

/// What an account is called: its own name, else its id in words, else its agent's name.
fn account_name(provider: &ServerProvider) -> String {
    let driver = provider.driver.as_str();
    let kind = match driver {
        "claudeAgent" => "Claude".to_owned(),
        "codex" => "Codex".to_owned(),
        "antigravity" => "Antigravity".to_owned(),
        other => in_words(other),
    };
    let own = provider
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    if let Some(name) = own.filter(|name| *name != kind) {
        return name.to_owned();
    }
    let id = provider.instance_id.as_str();
    if id != driver {
        let words = in_words(id);
        if !words.is_empty() {
            return words;
        }
    }
    kind
}

/// `workAccount-2` as `Work Account 2`.
fn in_words(slug: &str) -> String {
    let mut words = String::with_capacity(slug.len() + 4);
    let mut previous = ' ';
    for letter in slug.chars() {
        if letter == '_' || letter == '-' {
            if !words.ends_with(' ') {
                words.push(' ');
            }
        } else {
            if previous.is_ascii_lowercase() && letter.is_ascii_uppercase() {
                words.push(' ');
            }
            words.push(letter);
        }
        previous = letter;
    }
    let mut starts_word = true;
    words
        .trim()
        .chars()
        .map(|letter| {
            let is_word = letter.is_ascii_alphanumeric() || letter == '_';
            let shown = if starts_word && is_word {
                letter.to_ascii_uppercase()
            } else {
                letter
            };
            starts_word = !is_word;
            shown
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::sample::{chat, home, with_config, with_projects};
    use super::*;

    #[test]
    fn the_card_names_the_place_and_the_agent() {
        let run = json!({
            "projectId": "app",
            "branch": "vanish/fix",
            "worktreePath": r"C:\trees\app-fix\",
            "providerInstanceId": "claudeAgent",
            "modelSelection": { "instanceId": "claudeAgent", "model": "claude-opus-5-6" },
            "providerInstanceHistory": ["codex", "claudeAgent"],
            "lastError": "You've hit your limit",
            "lastErrorClass": "usage_limit",
        });
        let server = home(&[("thread", run), ("plain", json!({ "projectId": "gone" }))]);
        let server = with_projects(server, &[("app", json!({}))]);
        let details = |change: fn(&mut serde_json::Value), thread: &str| {
            let servers = [with_config(server.clone(), change)];
            details(&servers, &chat(thread), &ProjectGrouping::default())
        };
        let card = details(|_| (), "thread").unwrap();
        assert_eq!(card.project_title.as_deref(), Some("app"));
        assert_eq!(card.branch.as_deref(), Some("vanish/fix"));
        assert_eq!(card.worktree.as_deref(), Some("app-fix"));
        assert_eq!(card.earlier, ["Codex"]);
        assert_eq!(card.problem, Some(Problem::UsageLimit));
        let agent = card.agent.unwrap();
        assert_eq!(agent.driver, "claudeAgent");
        assert_eq!(agent.model, "Opus 5.6");
        assert_eq!(agent.name, None);

        // A color tells accounts apart, so the name shows with it.
        let colored = |config: &mut serde_json::Value| {
            config["providers"][1]["accentColor"] = "#12abEF".into();
            config["providers"][1]["displayName"] = "Work".into();
        };
        let agent = details(colored, "thread").unwrap().agent.unwrap();
        assert_eq!(agent.name.as_deref(), Some("Work"));
        assert_eq!(agent.color.as_deref(), Some("#12abEF"));

        let card = details(|_| (), "plain").unwrap();
        assert_eq!((card.project, card.problem), (None, None));
        assert_eq!(details(|_| (), "missing"), None);
    }
}
