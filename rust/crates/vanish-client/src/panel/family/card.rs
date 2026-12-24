//! Which model an agent runs on and where, for its hover card.

use unicode_normalization::UnicodeNormalization;
use vanish_contracts::{
    ModelSelection, OrchestrationProjectShell as ProjectShell, ProviderOptionDescriptor as Setting,
    ProviderOptionSelectionValue as Value, SelectProviderOptionDescriptor as Select,
    SelectProviderOptionDescriptorRole as Role, ServerProvider, ServerProviderModel,
};

use super::Card;
use crate::chat::ChatData;
use crate::composer::{REASONING_IDS, find_model, provider};
use crate::sidebar::{model_name, model_name_from_slug};
use crate::{Projects, ServerConfig, ServerSnapshot, ThreadShell};

/// Where the chat on screen works.
#[derive(Debug, Clone, Copy)]
struct Place<'a> {
    project: &'a str,
    branch: Option<&'a str>,
    worktree: Option<&'a str>,
}

/// What the agents of a chat are compared with.
#[derive(Debug, Clone, Copy)]
pub(super) struct Around<'a> {
    config: Option<&'a ServerConfig>,
    projects: &'a Projects,
    chat: Option<Place<'a>>,
}

/// What is known of the model an agent runs on.
#[derive(Debug, Clone, Copy)]
pub(super) struct Asked<'a> {
    /// The model it reported.
    pub model: Option<&'a str>,
    /// What it was started with.
    pub selection: Option<&'a ModelSelection>,
    /// The account it runs on.
    pub account: &'a str,
}

fn known(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty())
}

fn resolve<'a>(provider: &'a ServerProvider, model: &str) -> Option<&'a ServerProviderModel> {
    let listed = provider
        .models
        .iter()
        .map(|model| (model.slug.as_str(), model.name.as_str()));
    let slug = find_model(provider, listed, model)?;
    provider.models.iter().find(|model| model.slug == slug)
}

fn name(
    model: Option<&ServerProviderModel>,
    provider: Option<&ServerProvider>,
    slug: &str,
) -> String {
    match (model, provider) {
        (Some(model), Some(provider)) => model_name(model, provider.driver.as_str()),
        _ => model_name_from_slug(slug),
    }
}

fn option<'a>(selection: Option<&'a ModelSelection>, id: &str) -> Option<&'a Value> {
    let mut options = selection?.options.as_ref()?.0.iter();
    let option = options.find(|option| option.id == id)?;
    Some(&option.value)
}

fn choice(value: &Value) -> Option<&str> {
    match value {
        Value::Text(value) => Some(value),
        Value::Flag(_) => None,
    }
}

/// The settings of a model with several choices.
fn settings(model: Option<&ServerProviderModel>) -> impl Iterator<Item = &Select> {
    model
        .and_then(|model| model.capabilities.as_ref())
        .and_then(|can| can.option_descriptors.as_ref())
        .into_iter()
        .flatten()
        .filter_map(|setting| match setting {
            Setting::Select(setting) => Some(setting),
            Setting::Boolean(_) => None,
        })
}

/// The settings that can hold the effort, the likeliest first.
fn effort_ids(model: Option<&ServerProviderModel>) -> impl Iterator<Item = &str> {
    settings(model)
        .filter(|setting| setting.role == Some(Role::Reasoning))
        .map(|setting| setting.id.as_str())
        .chain(REASONING_IDS)
}

/// What a model calls the choice `value` of its setting `id`.
fn choice_name<'a>(
    model: Option<&'a ServerProviderModel>,
    id: &str,
    value: &str,
) -> Option<&'a str> {
    settings(model)
        .filter(|setting| setting.id == id)
        .flat_map(|setting| &setting.options)
        .find(|option| option.id == value)
        .map(|option| option.label.as_str())
}

/// The effort among the `chosen` options, as it was written when the model has no name for it.
fn effort<'a>(
    model: Option<&'a ServerProviderModel>,
    chosen: impl Fn(&str) -> Option<&'a str>,
) -> Option<String> {
    let (id, value) = effort_ids(model).find_map(|id| Some((id, known(chosen(id))?)))?;
    Some(choice_name(model, id, value).unwrap_or(value).to_owned())
}

fn last_folder(path: &str) -> String {
    let is_separator = |mark| matches!(mark, '/' | '\\');
    let path = path.trim_end_matches(is_separator);
    let folder = path.rsplit(is_separator).next().unwrap_or(path);
    folder.nfc().collect()
}

impl<'a> Around<'a> {
    pub fn new(server: &'a ServerSnapshot, thread: &str, chat: Option<&'a ChatData>) -> Self {
        let listed = || {
            let chat = server.chats.threads.get(thread)?;
            Some(Place {
                project: chat.project_id.as_str(),
                branch: chat.branch.as_deref(),
                worktree: chat.worktree_path.as_deref(),
            })
        };
        let opened = chat.map(|chat| Place {
            project: chat.thread.project_id.as_str(),
            branch: chat.thread.branch.as_deref(),
            worktree: chat.thread.worktree_path.as_deref(),
        });
        Self {
            config: server.config.as_deref(),
            projects: &server.chats.projects,
            chat: opened.or_else(listed),
        }
    }

    /// The kind of agent behind an account.
    pub fn driver(&self, account: &str) -> Option<&'a str> {
        Some(self.provider(account)?.driver.as_str())
    }

    fn provider(&self, account: &str) -> Option<&'a ServerProvider> {
        provider(self.config?, account)
    }

    fn project(&self, id: &str) -> Option<&'a ProjectShell> {
        self.projects.get(id).map(|project| &**project)
    }

    /// The branch an agent works on when it is not the one of the chat.
    pub fn other_branch(&self, agent: &'a ThreadShell) -> Option<&'a str> {
        let own = self.chat.and_then(|chat| chat.branch);
        known(agent.branch.as_deref()).filter(|branch| Some(*branch) != own)
    }

    /// The card of an agent; `chat` is its own chat when that is known.
    pub fn card(&self, asked: Asked, chat: Option<&ThreadShell>) -> Card {
        let selection = asked.selection;
        let selected = known(selection.map(|selection| selection.model.trim()));
        let reported = known(asked.model.map(str::trim)).or(selected);
        let provider = self.provider(asked.account);
        let find = |model: Option<&str>| resolve(provider?, model?);
        let selected_model = find(selected);
        // A reported name can be one the account does not list while the chosen one is listed.
        let model = find(reported).or(selected_model);
        let slug = model.map(|model| model.slug.as_str()).or(reported);
        let selected_slug = selected_model.map(|model| model.slug.as_str()).or(selected);
        let runs_as_selected = selected_slug == slug
            && selection.is_some_and(|selection| selection.instance_id.as_str() == asked.account);
        let selection = selection.filter(|_| runs_as_selected);
        Card {
            model: reported.map(|reported| name(model, provider, reported)),
            effort: effort(model, |id| choice(option(selection, id)?)),
            places: chat.map(|chat| self.places(chat)).unwrap_or_default(),
        }
    }

    /// The card of a chat by what the user chose for it. Its program can have `reported` options
    /// that the user left open.
    pub fn chat_card(&self, chosen: &ModelSelection, reported: Option<&ModelSelection>) -> Card {
        let provider = self.provider(chosen.instance_id.as_str());
        let model = provider.and_then(|provider| resolve(provider, &chosen.model));
        let reported = reported.filter(|reported| {
            (&reported.instance_id, &reported.model) == (&chosen.instance_id, &chosen.model)
        });
        let listed = model.filter(|model| model.slug == chosen.model);
        // Options of the model before can still be there: only what this one has a name for counts.
        let effort = effort_ids(listed).find_map(|id| {
            let value = option(Some(chosen), id).or_else(|| option(reported, id))?;
            choice_name(listed, id, choice(value)?)
        });
        Card {
            model: Some(name(model, provider, &chosen.model)),
            effort: effort.map(str::to_owned),
            places: Vec::new(),
        }
    }

    /// The card of a workflow's member, which has a model and an effort of its own.
    pub fn member_card(&self, account: &str, model: Option<&str>, level: Option<&str>) -> Card {
        let Some(slug) = known(model.map(str::trim)) else {
            return Card::default();
        };
        let provider = self.provider(account);
        let model = provider.and_then(|provider| resolve(provider, slug));
        Card {
            model: Some(name(model, provider, slug)),
            effort: effort(model, |id| level.filter(|_| id == "effort")),
            places: Vec::new(),
        }
    }

    /// What differs between where an agent works and where the chat does.
    fn places(&self, agent: &ThreadShell) -> Vec<(&'static str, String)> {
        let Some(chat) = self.chat else {
            return Vec::new();
        };
        let mut places = Vec::new();
        let project = self.project(agent.project_id.as_str());
        if let Some(project) = project.filter(|project| project.id.as_str() != chat.project) {
            places.push(("Project", project.title.clone()));
        }
        let root = |project: Option<&'a ProjectShell>| Some(project?.workspace_root.as_str());
        let from = known(chat.worktree.or_else(|| root(self.project(chat.project))));
        let worktree = agent.worktree_path.as_deref();
        let to = known(worktree.or_else(|| root(project)));
        if let (Some(from), Some(to)) = (from, to)
            && from != to
        {
            let branch = agent.branch.as_deref();
            let label = if known(branch).is_some() {
                "Branch"
            } else if known(worktree).is_some() {
                "Worktree"
            } else {
                "Workspace"
            };
            places.push((label, branch.map_or_else(|| last_folder(to), str::to_owned)));
        }
        places
    }
}
