//! The card beside a chat: `vanish_client::panel` works it out, this follows it for TSX.

use std::rc::Rc;

use nsh_core::prelude::*;
use vanish_client::composer::context_use;
use vanish_client::contracts::{ProjectScriptIcon as Icon, ServerProvider};
use vanish_client::panel::{editors, limits, tasks};
use vanish_client::settings::scripts;
use vanish_client::sidebar::{ListedPullRequest, pull_requests};
use vanish_client::{Changes, ChatKey, Client, ServerKey};

use crate::live::{self, Listening, LiveValue};
use crate::sidebar::{driver, millis, now};
use crate::threads::{Checks, Provider, PullRequestState, PullRequestStatus};

/// The picture of a script.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum PanelScriptIcon {
    Play,
    Test,
    Lint,
    Configure,
    Build,
    Debug,
}

/// A script of the chat's project.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PanelScript {
    /// Its id.
    pub id: String,
    /// The name people see.
    pub name: String,
    /// What runs in the terminal.
    pub command: String,
    /// Its picture.
    pub icon: PanelScriptIcon,
    /// Runs by itself after a worktree was made.
    pub on_worktree: bool,
    /// Its shell ends when the chat settles.
    pub stop_on_settle: bool,
    /// What the browser opens once it runs.
    pub preview: Option<String>,
}

/// How fast a limit is used, measured by the time that has passed.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum LimitPace {
    Ahead,
    On,
    Under,
}

/// How close to its end a limit is.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum LimitTone {
    Warning,
    Error,
}

/// One limit of an account.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PanelLimit {
    /// Its id with the provider.
    pub id: String,
    /// Such as "5h" or "Weekly".
    pub label: String,
    /// Percent that is left.
    pub left: u32,
    /// Percent of the time left until it starts over.
    pub time_left: Option<u32>,
    /// Null when its time is not known.
    pub pace: Option<LimitPace>,
    /// Null while there is no need to look.
    pub tone: Option<LimitTone>,
    /// When it starts over, in epoch milliseconds.
    pub resets_at: Option<f64>,
}

/// The limits of the account the chat runs on.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PanelLimits {
    /// Whose agent it is.
    pub provider: Option<Provider>,
    /// The account's name.
    pub label: String,
    /// All of them, in order.
    pub limits: Vec<PanelLimit>,
    /// Which of them the folded line shows.
    pub summary: Vec<u32>,
    /// How many it leaves out.
    pub more: u32,
    /// The line shows the weekly limit, which says enough to stay folded.
    pub weekly: bool,
    /// Why there are none.
    pub notice: Option<String>,
}

/// How full the model's context is, in tokens.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PanelContext {
    /// What the conversation takes.
    pub used: f64,
    /// What the model can hold.
    pub max: Option<f64>,
    /// The used share.
    pub percent: Option<u32>,
    /// Where the provider summarizes by itself.
    pub compact_at: Option<f64>,
    /// What the last turn sent.
    pub input: Option<f64>,
    /// How much of that the provider still knew.
    pub cached: Option<f64>,
    /// What came back.
    pub output: Option<f64>,
}

/// A pull request of the chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PanelPullRequest {
    /// Its number in the repository.
    pub number: u32,
    /// Its page.
    pub url: String,
    /// Null until a server read it.
    pub title: Option<String>,
    /// How far it is.
    pub state: PullRequestStatus,
    /// Null while nobody read them, or when it has none.
    pub checks: Option<Checks>,
    /// The server tells the chat what happens to it.
    pub watched: bool,
    /// Its server, like `github.com`; null for one that only belongs to the chat's branch.
    pub host: Option<String>,
    /// `owner/name`; null for one that only belongs to the chat's branch.
    pub repository: Option<String>,
}

impl From<ListedPullRequest> for PanelPullRequest {
    fn from(linked: ListedPullRequest) -> Self {
        let shown = PullRequestState::from(linked.pull_request);
        let (host, repository) = linked.link.unzip();
        Self {
            number: shown.number,
            url: shown.url,
            title: linked.title,
            state: shown.state,
            checks: shown.checks,
            watched: linked.watched,
            host,
            repository,
        }
    }
}

/// How far a task is.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum PanelTaskProgress {
    Pending,
    Running,
    Done,
}

/// A task of the agent's newest list.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PanelTask {
    /// Names it in the list.
    pub id: String,
    /// What to do.
    pub text: String,
    /// How far it is.
    pub progress: PanelTaskProgress,
    /// How long a finished one took, in milliseconds.
    pub took: Option<f64>,
}

/// What the card shows.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ThreadPanelState {
    /// The chat is on this computer.
    pub this_machine: bool,
    /// Editors here can open its folder.
    pub reachable: bool,
    /// The folder it works in; null for a chat without one.
    pub folder: Option<String>,
    /// The scripts of its project.
    pub scripts: Vec<PanelScript>,
    /// The one a single press runs.
    pub primary: Option<String>,
    /// Null while nobody asked for them.
    pub limits: Option<PanelLimits>,
    /// Null before the first turn.
    pub context: Option<PanelContext>,
    /// The one the chat is about comes first.
    pub pull_requests: Vec<PanelPullRequest>,
    /// Empty while the agent keeps no list.
    pub tasks: Vec<PanelTask>,
}

fn panel_limits(account: &ServerProvider) -> Option<PanelLimits> {
    let limits = limits::limits(account, now())?;
    let provider = driver(account.driver.as_str());
    let name = account
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(match provider {
            Some(Provider::Claude) => "Claude",
            Some(Provider::Codex) => "Codex",
            Some(Provider::Antigravity) => "Antigravity",
            None => "Usage limits",
        });
    let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    Some(PanelLimits {
        provider,
        label: name.to_owned(),
        summary: limits.summary.iter().copied().map(count).collect(),
        more: count(limits.more),
        weekly: limits.weekly,
        notice: limits.notice,
        limits: limits
            .limits
            .into_iter()
            .map(|limit| PanelLimit {
                id: limit.id,
                label: limit.label,
                left: limit.left.into(),
                time_left: limit.time_left.map(Into::into),
                pace: limit.pace.map(|pace| match pace {
                    limits::Pace::Ahead => LimitPace::Ahead,
                    limits::Pace::On => LimitPace::On,
                    limits::Pace::Under => LimitPace::Under,
                }),
                tone: match limit.tone {
                    limits::Tone::Plain => None,
                    limits::Tone::Warning => Some(LimitTone::Warning),
                    limits::Tone::Error => Some(LimitTone::Error),
                },
                resets_at: limit.resets_at.map(millis),
            })
            .collect(),
    })
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
fn panel_context(client: &Client, chat: &ChatKey) -> Option<PanelContext> {
    let snapshot = client.chat(chat)?;
    let used = context_use(snapshot.data.as_ref()?)?;
    let tokens = |count: u64| count as f64;
    let max = used.max.filter(|max| *max > 0).map(tokens);
    Some(PanelContext {
        used: tokens(used.used),
        max,
        percent: max.map(|max| (tokens(used.used) / max * 100.0).min(100.0).round() as u32),
        compact_at: used.compact_at.map(tokens),
        input: used.input.map(tokens),
        cached: used.cached.map(tokens),
        output: used.output.map(tokens),
    })
}

#[allow(clippy::cast_precision_loss)]
fn panel_tasks(client: &Client, chat: &ChatKey) -> Vec<PanelTask> {
    let snapshot = client.chat(chat);
    let data = snapshot.as_ref().and_then(|chat| chat.data.as_ref());
    let tasks = data.map(|data| tasks::tasks(data)).unwrap_or_default();
    tasks
        .into_iter()
        .map(|task| PanelTask {
            id: task.id,
            text: task.text,
            progress: match task.progress {
                tasks::Progress::Pending => PanelTaskProgress::Pending,
                tasks::Progress::Running => PanelTaskProgress::Running,
                tasks::Progress::Done => PanelTaskProgress::Done,
            },
            took: task.took.map(|took| took as f64),
        })
        .collect()
}

/// What the card stands beside.
enum Beside {
    Chat(ChatKey),
    /// A new chat, in a project or in none.
    New(ServerKey, Option<String>),
}

impl Beside {
    fn server(&self) -> &ServerKey {
        match self {
            Self::Chat(chat) => &chat.server,
            Self::New(server, _) => server,
        }
    }
}

fn read(client: &Client, beside: &Beside) -> ThreadPanelState {
    let Some(server) = client.server(beside.server()) else {
        return ThreadPanelState::default();
    };
    let (thread, project) = match beside {
        Beside::Chat(chat) => {
            let Some(thread) = server.chats.threads.get(&chat.thread) else {
                return ThreadPanelState::default();
            };
            (Some(thread), Some(thread.project_id.as_str()))
        }
        Beside::New(_, project) => (None, project.as_deref()),
    };
    let project = project.and_then(|project| server.chats.projects.get(project));
    let config = server.config.as_deref();
    let list = match (config, project) {
        (Some(config), Some(project)) => scripts::scripts(config, project),
        _ => &[],
    };
    let account = config.and_then(|config| {
        config.providers.iter().find(|account| {
            thread.is_some_and(|thread| account.instance_id == thread.provider_instance_id)
        })
    });
    ThreadPanelState {
        this_machine: server.this_machine,
        reachable: server.this_machine || editors::route(&server).is_some(),
        folder: thread
            .and_then(|thread| thread.worktree_path.clone())
            .or_else(|| project.map(|project| project.workspace_root.clone())),
        scripts: list
            .iter()
            .map(|script| PanelScript {
                id: script.id.clone(),
                name: script.name.clone(),
                command: script.command.clone(),
                icon: match script.icon {
                    Icon::Play => PanelScriptIcon::Play,
                    Icon::Test => PanelScriptIcon::Test,
                    Icon::Lint => PanelScriptIcon::Lint,
                    Icon::Configure => PanelScriptIcon::Configure,
                    Icon::Build => PanelScriptIcon::Build,
                    Icon::Debug => PanelScriptIcon::Debug,
                },
                on_worktree: script.run_on_worktree_create,
                stop_on_settle: script.stop_on_settle == Some(true),
                preview: (script.auto_open_preview == Some(true))
                    .then(|| script.preview_url.clone())
                    .flatten(),
            })
            .collect(),
        primary: scripts::primary(list).map(|script| script.id.clone()),
        limits: account.and_then(panel_limits),
        context: match beside {
            Beside::Chat(chat) => panel_context(client, chat),
            Beside::New(..) => None,
        },
        pull_requests: thread
            .map(|thread| pull_requests(thread).into_iter().map(Into::into).collect())
            .unwrap_or_default(),
        tasks: match beside {
            Beside::Chat(chat) => panel_tasks(client, chat),
            Beside::New(..) => Vec::new(),
        },
    }
}

fn touches(changes: &Changes, beside: &Beside) -> bool {
    let chat = match beside {
        Beside::Chat(chat) => Some(chat),
        Beside::New(..) => None,
    };
    let server = changes.servers.get(beside.server()).is_some_and(|server| {
        server.config
            || server.projects
            || server.chats_reset
            || chat.is_some_and(|chat| server.chats.contains(&chat.thread))
    });
    // Text that streams in changes nothing here.
    let chat = chat
        .and_then(|chat| changes.chats.get(chat))
        .is_some_and(|chat| chat.reset || chat.activity || !chat.items.is_empty());
    server || chat || changes.server_list
}

/// The card beside one chat.
#[class]
pub struct ThreadPanelFeed {
    state: LiveValue<ThreadPanelState>,
    /// Keeps the chat's own data coming.
    _open: Option<Listening>,
}

#[class]
impl ThreadPanelFeed {
    /// Follows a chat of a server, or without `thread` a new one in `project`.
    pub fn new(server: String, thread: Option<String>, project: Option<String>) -> Self {
        let server = ServerKey::new(server);
        let chat = thread.map(|thread| ChatKey::new(server.clone(), thread));
        let beside = Rc::new(match &chat {
            Some(chat) => Beside::Chat(chat.clone()),
            None => Beside::New(server, project),
        });
        let touched = Rc::clone(&beside);
        Self {
            state: LiveValue::new(
                move |changes| touches(changes, &touched),
                move |client| read(client, &beside),
            ),
            _open: chat.map(|chat| live::open_chat(chat, |_, _| {})),
        }
    }

    /// What it shows.
    pub fn now(&self) -> ThreadPanelState {
        self.state.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(state)] listener: Callback<ThreadPanelState>) -> Stop {
        self.state.on_change(listener)
    }

    /// Works out again how fast the limits are used, because time has passed.
    pub fn refresh(&self) {
        self.state.refresh();
    }
}
