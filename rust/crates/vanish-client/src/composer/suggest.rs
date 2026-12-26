//! What can be put into a message after `@`, `$` and `/`.

use std::collections::HashSet;

use vanish_contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2ThreadHandoff as Handoff, ProjectEntry, ProjectEntryKind, ServerProvider,
    ServerProviderSkill, ServerProviderSlashCommand,
};

use super::links::file_link;
use super::models::{Selection, provider, providers, workspace};
use super::records::thread_link;
use crate::chat::ChatData;
use crate::sidebar::is_scratch;
use crate::{Id, ServerConfig, ServerSnapshot, ThreadShell};

/// Files and folders asked for at once.
pub const MAX_FILES: u64 = 80;
const MAX_THREADS: usize = 5;
const MAX_MODELS: usize = 5;
const MAX_PROJECTS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    /// `@`: files, folders, chats, projects and models.
    Mention,
    /// `$`: skills.
    Skill,
    /// `/`: commands and skills.
    Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionKind {
    File,
    Folder,
    Thread,
    Model,
    Skill,
    /// A command of the provider.
    Command,
    /// A command of the app.
    App,
}

/// What the app does instead of inserting a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppAction {
    Model,
    Side,
    Fork,
    Clear,
    Secret,
    /// Shows how much is left of the account.
    Limits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub id: String,
    pub kind: SuggestionKind,
    pub label: String,
    pub detail: Option<String>,
    pub badge: Option<String>,
    /// What takes the place of the typed word.
    pub insert: String,
    pub action: Option<AppAction>,
    /// Why it cannot be chosen now.
    pub disabled: Option<&'static str>,
}

/// Where the user writes.
#[derive(Clone, Copy)]
pub struct Place<'a> {
    /// The chat, once there is one.
    pub chat: Option<&'a ChatData>,
    pub config: Option<&'a ServerConfig>,
    pub selection: Option<&'a Selection>,
    /// The folder the agent works in.
    pub folder: Option<&'a str>,
    /// Skills are listed after `/` too.
    pub skills_are_commands: bool,
}

/// The scores of a match: smaller is better.
struct Scale {
    exact: usize,
    prefix: usize,
    /// At the start of a word inside.
    word: usize,
    inside: usize,
    /// All letters in order, anywhere.
    scattered: Option<usize>,
}

const NAME: Scale = Scale {
    exact: 0,
    prefix: 2,
    word: 4,
    inside: 6,
    scattered: Some(100),
};
const LABEL: Scale = Scale {
    exact: 1,
    prefix: 3,
    word: 5,
    inside: 7,
    scattered: Some(110),
};
const SHORT: Scale = Scale {
    exact: 20,
    prefix: 22,
    word: 24,
    inside: 26,
    scattered: None,
};
const LONG: Scale = Scale {
    exact: 30,
    prefix: 32,
    word: 34,
    inside: 36,
    scattered: None,
};
const SCOPE: Scale = Scale {
    exact: 40,
    prefix: 42,
    word: 44,
    inside: 44,
    scattered: None,
};

/// How well `value` matches; both in lower case.
fn score(value: &str, query: &str, scale: &Scale) -> Option<usize> {
    if value.is_empty() || query.is_empty() {
        return None;
    }
    if value == query {
        return Some(scale.exact);
    }
    let longer = value.len().saturating_sub(query.len()).min(64);
    if value.starts_with(query) {
        return Some(scale.prefix + longer);
    }
    if let Some(first) = value.find(query) {
        let word = value
            .match_indices(query)
            .find(|(at, _)| value[..*at].ends_with([' ', '-', '_', '/']));
        return Some(match word {
            Some((at, _)) => scale.word + at * 2 + longer,
            None => scale.inside + first * 2 + longer,
        });
    }
    let scattered = scale.scattered?;
    let mut from = 0;
    let mut first = None;
    let mut gaps = 0;
    for character in query.chars() {
        let at = from + value[from..].find(character)?;
        match first {
            None => first = Some(at),
            Some(_) => gaps += at - from,
        }
        from = at + character.len_utf8();
    }
    let first = first.unwrap_or_default();
    let span = from - first - query.len().min(from - first);
    Some(scattered + first * 2 + gaps * 3 + span + longer)
}

fn lower(text: Option<&str>) -> String {
    text.unwrap_or_default().trim().to_lowercase()
}

fn skill_label(skill: &ServerProviderSkill) -> &str {
    let own = skill.display_name.as_deref().map_or("", str::trim);
    if own.is_empty() { &skill.name } else { own }
}

fn skill_score(skill: &ServerProviderSkill, query: &str) -> Option<usize> {
    let label = skill_label(skill);
    [
        score(&lower(Some(&skill.name)), query, &NAME),
        score(&lower(Some(label)), query, &LABEL),
        score(&lower(skill.short_description.as_deref()), query, &SHORT),
        score(&lower(skill.description.as_deref()), query, &LONG),
        score(&lower(skill.scope.as_deref()), query, &SCOPE),
    ]
    .into_iter()
    .flatten()
    .min()
}

/// The skills the user can start, each name once.
fn skills<'a>(provider: &'a ServerProvider, folder: Option<&str>) -> Vec<&'a ServerProviderSkill> {
    let here = folder.and_then(|folder| workspace(provider, folder));
    let found = here.map_or(&provider.skills, |here| &here.skills);
    let mut names = HashSet::new();
    found
        .iter()
        .filter(|skill| skill.enabled && skill.user_invocable != Some(false))
        .filter(|skill| names.insert(lower(Some(&skill.name))))
        .collect()
}

fn commands<'a>(
    provider: &'a ServerProvider,
    folder: Option<&str>,
) -> &'a [ServerProviderSlashCommand] {
    let here = folder.and_then(|folder| workspace(provider, folder));
    here.map_or(&provider.slash_commands, |here| &here.slash_commands)
}

fn skill_suggestion(skill: &ServerProviderSkill) -> Suggestion {
    let detail = skill
        .short_description
        .as_ref()
        .or(skill.description.as_ref());
    Suggestion {
        id: format!("skill/{}", skill.name),
        kind: SuggestionKind::Skill,
        label: skill_label(skill).to_owned(),
        detail: detail.cloned(),
        badge: skill.scope.clone().filter(|scope| !scope.trim().is_empty()),
        insert: format!("${}", skill.name),
        action: None,
        disabled: None,
    }
}

fn app_command(name: &str, detail: &str, action: AppAction) -> Suggestion {
    Suggestion {
        id: format!("app/{name}"),
        kind: SuggestionKind::App,
        label: format!("/{name}"),
        detail: Some(detail.to_owned()),
        badge: None,
        insert: match action {
            AppAction::Side => "/side".to_owned(),
            _ => String::new(),
        },
        action: Some(action),
        disabled: None,
    }
}

/// Why no side chat can start from this one.
fn no_side_chat(chat: &ChatData) -> Option<&'static str> {
    let lineage = &chat.thread.lineage;
    if lineage.side_chat == Some(true) {
        Some("Side chats cannot start side chats.")
    } else if lineage.relationship_to_parent == Some(Relationship::Subagent) {
        Some("Chats of helpers cannot start side chats.")
    } else if !chat.runs.values().any(|run| run.started_at.is_some()) {
        Some("Side chats start after the first message.")
    } else {
        None
    }
}

fn app_commands(place: Place<'_>) -> Vec<Suggestion> {
    let mut found = vec![app_command(
        "model",
        "Switch the model of this chat",
        AppAction::Model,
    )];
    if let Some(chat) = place.chat {
        let mut side = app_command("side", "Ask something in a side chat", AppAction::Side);
        side.disabled = no_side_chat(chat);
        let mut fork = app_command(
            "fork",
            "Continue in a new chat from the last answer",
            AppAction::Fork,
        );
        if !chat.runs.values().any(|run| run.completed_at.is_some()) {
            fork.disabled = Some("There is no answer to go on from yet.");
        }
        let mut clear = app_command(
            "clear",
            "Start fresh; earlier messages stay visible",
            AppAction::Clear,
        );
        if chat.runs.is_empty() {
            clear.disabled = Some("There is nothing to leave behind yet.");
        }
        found.extend([side, fork, clear]);
    }
    let provider = place
        .config
        .zip(place.selection)
        .and_then(|(config, selection)| provider(config, &selection.instance));
    let limits = provider.and_then(|provider| provider.usage_limits.as_ref());
    if limits.is_some_and(|limits| !limits.windows.is_empty()) {
        found.push(app_command(
            "usage-limits",
            "Show how much is left of this account",
            AppAction::Limits,
        ));
    }
    found.push(app_command(
        "secret",
        "Add a key or password, kept out of the chat",
        AppAction::Secret,
    ));
    found
}

fn provider_command(command: &ServerProviderSlashCommand) -> Suggestion {
    let hint = command.input.as_ref().map(|input| input.hint.clone());
    Suggestion {
        id: format!("command/{}", command.name),
        kind: SuggestionKind::Command,
        label: format!("/{}", command.name),
        detail: Some(
            command
                .description
                .clone()
                .filter(|text| !text.trim().is_empty())
                .or(hint)
                .unwrap_or_else(|| "Command of the agent".to_owned()),
        ),
        badge: None,
        insert: format!("/{}", command.name),
        action: None,
        disabled: None,
    }
}

/// Keeps what matches, the best first. Equal ones keep their order.
fn ranked(
    found: Vec<Suggestion>,
    scores: impl Fn(&Suggestion) -> Option<usize>,
) -> Vec<Suggestion> {
    let mut ranked: Vec<(usize, Suggestion)> = found
        .into_iter()
        .filter_map(|suggestion| Some((scores(&suggestion)?, suggestion)))
        .collect();
    ranked.sort_by_key(|(score, _)| *score);
    ranked
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect()
}

/// Skills after `$`, or commands and skills after `/`.
#[must_use]
pub fn suggest(place: Place<'_>, marker: Marker, query: &str, at_start: bool) -> Vec<Suggestion> {
    let query = query.trim().trim_start_matches(['/', '$']).to_lowercase();
    let provider = place
        .config
        .zip(place.selection)
        .and_then(|(config, selection)| provider(config, &selection.instance));
    let skills = provider.map_or_else(Vec::new, |provider| skills(provider, place.folder));
    let as_skill = |suggestion: &Suggestion, query: &str| {
        let name = suggestion.insert.strip_prefix('$')?;
        let skill = skills.iter().find(|skill| skill.name == name)?;
        skill_score(skill, query)
    };
    if marker == Marker::Skill {
        let found: Vec<Suggestion> = skills.iter().map(|skill| skill_suggestion(skill)).collect();
        if query.is_empty() {
            return found;
        }
        return ranked(found, |suggestion| as_skill(suggestion, &query));
    }
    let mut found = app_commands(place);
    if at_start {
        let names: HashSet<String> = skills
            .iter()
            .filter(|_| place.skills_are_commands)
            .map(|skill| lower(Some(&skill.name)))
            .collect();
        let started = place.chat.is_some_and(|chat| !chat.runs.is_empty());
        let own = provider.map_or(&[][..], |provider| commands(provider, place.folder));
        found.extend(
            own.iter()
                // The app has its own of these; a skill is listed as a skill.
                .filter(|command| {
                    !matches!(
                        command.name.as_str(),
                        "fork" | "clear" | "model" | "usage-limits"
                    )
                })
                .filter(|command| command.name != "compact" || started)
                .filter(|command| !names.contains(&lower(Some(&command.name))))
                .map(provider_command),
        );
    } else {
        found.retain(|command| {
            !matches!(
                command.action,
                Some(AppAction::Side | AppAction::Fork | AppAction::Clear)
            )
        });
    }
    if place.skills_are_commands {
        found.extend(skills.iter().map(|skill| skill_suggestion(skill)));
    }
    if query.is_empty() {
        return found;
    }
    ranked(found, |suggestion| {
        if suggestion.kind == SuggestionKind::Skill {
            return as_skill(suggestion, &query);
        }
        let name = lower(suggestion.label.strip_prefix('/'));
        let detail = lower(suggestion.detail.as_deref());
        [score(&name, &query, &NAME), score(&detail, &query, &SHORT)]
            .into_iter()
            .flatten()
            .min()
    })
}

fn is_listed(thread: &ThreadShell) -> bool {
    thread.archived_at.is_none()
        && thread.deleted_at.is_none()
        && thread.delegated_from.is_none()
        && thread.lineage.relationship_to_parent != Some(Relationship::Subagent)
        && thread.lineage.workflow_step != Some(true)
        && !matches!(thread.handoff, Some(Handoff::Departed(_)))
}

/// The chats whose title has every word of the query, the newest first. An agent reads only those
/// of its own server.
#[must_use]
pub fn suggest_threads(
    server: &ServerSnapshot,
    current: Option<&Id>,
    query: &str,
) -> Vec<Suggestion> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (id, thread) in server.chats.threads.iter() {
        if Some(id) == current || !is_listed(thread) {
            continue;
        }
        let title = thread.title.to_lowercase();
        if !words.iter().all(|word| title.contains(word)) {
            continue;
        }
        let kind = if thread.lineage.side_chat == Some(true) {
            "Side chat"
        } else {
            "Chat"
        };
        let suggestion = Suggestion {
            id: format!("thread/{id}"),
            kind: SuggestionKind::Thread,
            label: thread.title.clone(),
            detail: Some(kind.to_owned()),
            badge: None,
            insert: thread_link(id, &thread.title),
            action: None,
            disabled: None,
        };
        let starts = title.starts_with(words[0]);
        found.push(((!starts, -thread.updated_at.epoch_millis()), suggestion));
    }
    found.sort_by_key(|(order, _)| *order);
    found.truncate(MAX_THREADS);
    found
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect()
}

fn best(mut found: Vec<(usize, Suggestion)>, most: usize) -> Vec<Suggestion> {
    found.sort_by_key(|(score, _)| *score);
    found.truncate(most);
    found
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect()
}

/// The file of a skill that the chosen account finds in the folder.
#[must_use]
pub fn skill_file(
    config: &ServerConfig,
    selection: &Selection,
    folder: &str,
    name: &str,
) -> Option<String> {
    let provider = provider(config, &selection.instance)?;
    let skills = workspace(provider, folder).map_or(&provider.skills, |here| &here.skills);
    let skill = skills.iter().find(|skill| skill.name == name)?;
    // One that the agent keeps in memory has an address in place of a file.
    (!skill.path.contains("://")).then(|| skill.path.clone())
}

/// Other projects of the server, by their folders.
#[must_use]
pub fn suggest_projects(
    server: &ServerSnapshot,
    current: Option<&Id>,
    query: &str,
) -> Vec<Suggestion> {
    let query = query.trim().to_lowercase();
    let projects = server.chats.projects.iter().filter(|(id, project)| {
        Some(*id) != current && !is_scratch(server, &project.workspace_root)
    });
    let found = projects.filter_map(|(id, project)| {
        let root = &project.workspace_root;
        let suggestion = Suggestion {
            id: format!("project/{id}"),
            kind: SuggestionKind::Folder,
            label: project.title.clone(),
            detail: Some(root.clone()),
            badge: Some("Project".to_owned()),
            insert: file_link(root),
            action: None,
            disabled: None,
        };
        Some((
            score(&project.title.to_lowercase(), &query, &NAME)?,
            suggestion,
        ))
    });
    best(found.collect(), MAX_PROJECTS)
}

/// Models that work now, as an agent names them to hand work over.
#[must_use]
pub fn suggest_models(
    config: &ServerConfig,
    project: Option<&str>,
    query: &str,
) -> Vec<Suggestion> {
    let query = query.trim().to_lowercase();
    let mut found = Vec::new();
    for account in providers(config, project, None) {
        if account.problem.is_some() {
            continue;
        }
        for model in account.models.iter().filter(|model| !model.is_legacy) {
            let scores = [
                score(&model.name.to_lowercase(), &query, &NAME),
                score(&model.slug.to_lowercase(), &query, &LABEL),
            ];
            let Some(score) = scores
                .into_iter()
                .flatten()
                .min()
                .filter(|score| *score < 100)
            else {
                continue;
            };
            let suggestion = Suggestion {
                id: format!("model/{}/{}", account.instance, model.slug),
                kind: SuggestionKind::Model,
                label: model.name.clone(),
                detail: Some(account.label.clone()),
                badge: None,
                insert: format!("model:{}/{}", account.instance, model.slug),
                action: None,
                disabled: None,
            };
            found.push((score, suggestion));
        }
    }
    best(found, MAX_MODELS)
}

/// The files and folders that the server found, as it ranked them.
#[must_use]
pub fn suggest_files(entries: Vec<ProjectEntry>) -> Vec<Suggestion> {
    entries
        .into_iter()
        .map(|entry| {
            let path = entry.path.trim_end_matches('/');
            let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
            Suggestion {
                id: format!("path/{path}"),
                kind: if entry.kind == ProjectEntryKind::Directory {
                    SuggestionKind::Folder
                } else {
                    SuggestionKind::File
                },
                label: name.to_owned(),
                detail: (!parent.is_empty()).then(|| parent.to_owned()),
                badge: None,
                insert: file_link(path),
                action: None,
                disabled: None,
            }
        })
        .collect()
}
