//! The sidebar: `vanish_client::sidebar` decides what is listed and what an action does; this
//! keeps the choices of this device and hands TSX rows, a summary and answers.

mod shape;

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use nsh_core::prelude::*;
use vanish_client::composer::{HandoffReview, handoff_options, scheduled_move};
use vanish_client::contracts::{self, OrchestrationThreadSearchMatch as Found, methods};
use vanish_client::sidebar::{self as side, drop, groups, search, snooze};
use vanish_client::{Changes, ChatKey, Client, Phase, ServerKey, ServerSnapshot, ThreadCommand};

use crate::composer::ComposerHandoffAsk;
use crate::live::{self, ListChange, LiveList, LiveValue, Rows};
use crate::pictures::{self, Place};
use crate::threads::Provider;
use shape::{
    SidebarAction, SidebarChat, SidebarDestination, SidebarDetails, SidebarDirection, SidebarDrop,
    SidebarGroupVerb, SidebarHit, SidebarMenu, SidebarName, SidebarOptions, SidebarProject,
    SidebarRow, SidebarSnooze, SidebarSummary, SidebarVerb,
};
pub use shape::{
    SidebarGrouping, SidebarGroupingRule, SidebarMark, driver, millis, project_grouping, whole,
};

/// How many threads a search lists.
const HITS: usize = 50;
/// How many places in messages each server is asked for.
const MESSAGES: u64 = 50;
/// How many steps can be taken back. TSX offers them for a few seconds only.
const STEPS: usize = 100;

/// Inline storage for up to 3 providers (the sidebar emits at most 1 current + 2 earlier).
#[derive(Debug, Clone, PartialEq)]
enum Providers {
    Inline { len: u8, items: [Provider; 3] },
    Many(Vec<Provider>),
}

impl Providers {
    const fn empty() -> Self {
        Self::Inline {
            len: 0,
            items: [Provider::Claude; 3],
        }
    }

    fn from_config(
        config: Option<&vanish_client::ServerConfig>,
        accounts: &[vanish_client::Id],
    ) -> Self {
        let Some(config) = config else {
            return Self::empty();
        };
        let mut items = [Provider::Claude; 3];
        let mut len = 0_usize;
        let mut overflow: Option<Vec<Provider>> = None;
        for account in accounts {
            let Some(known) = config
                .providers
                .iter()
                .find(|provider| provider.instance_id.as_str() == &**account)
            else {
                continue;
            };
            let Some(provider) = driver(known.driver.as_str()) else {
                continue;
            };
            if let Some(vec) = &mut overflow {
                vec.push(provider);
            } else if len < items.len() {
                items[len] = provider;
                len += 1;
            } else {
                let mut vec = items.to_vec();
                vec.push(provider);
                overflow = Some(vec);
            }
        }
        overflow.map_or(
            Self::Inline {
                len: u8::try_from(len).unwrap_or(u8::MAX),
                items,
            },
            Self::Many,
        )
    }

    fn to_vec(&self) -> Vec<Provider> {
        match self {
            Self::Inline { len, items } => items[..usize::from(*len)].to_vec(),
            Self::Many(vec) => vec.clone(),
        }
    }
}

/// A row with what the list itself does not know of its server.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    row: side::Row,
    label: SharedString,
    providers: Providers,
    /// The agents a folded line shows, for each status.
    hidden: Vec<Providers>,
}

/// What the servers found in the messages for a query.
#[derive(Default)]
struct Messages {
    query: String,
    found: Vec<(ServerKey, Found)>,
}

thread_local! {
    static CHOICES: RefCell<SidebarOptions> = RefCell::new(SidebarOptions::default());
    /// The options the list on screen was made with, and that list.
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    static ROWS: LiveList<Line> = LiveList::new(moves_rows, read);
    /// Read again by `read`, never on its own.
    static SUMMARY: LiveValue<SidebarSummary> = LiveValue::new(|_| false, |_| {
        let (_, list) = shown();
        SidebarSummary::from(&*list)
    });
    static PROJECTS: LiveList<Project> = LiveList::new(moves_rows, read_projects);
    static MESSAGES_FOUND: RefCell<Messages> = RefCell::new(Messages::default());
    /// Counts the searches, so that a late answer to an older one is dropped.
    static SEARCHES: Cell<u64> = const { Cell::new(0) };
    /// What takes the latest steps back, by the number TSX gave them.
    static UNDO: RefCell<VecDeque<(u32, side::Commands)>> = const { RefCell::new(VecDeque::new()) };
}

fn moves_rows(changes: &Changes) -> bool {
    changes.server_list
        || changes.servers.values().any(|server| {
            server.chats_reset
                || server.list_status
                || server.projects
                || server.config
                || server.connection
                || !server.chats.is_empty()
                || !server.chats_removed.is_empty()
        })
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_millis()).ok())
        .unwrap_or_default()
}

/// Copies no record: a snapshot is a handful of shared pointers.
fn snapshots(client: &Client) -> Vec<ServerSnapshot> {
    client
        .servers()
        .iter()
        .map(|server| ServerSnapshot::clone(server))
        .collect()
}

fn read(client: &Client) -> Rows<Line> {
    let servers = snapshots(client);
    let options = CHOICES.with_borrow(|choices| choices.list(now()));
    let (shown, rows) = lines(&servers, options);
    SHOWN.set(Some(shown));
    SUMMARY.with(LiveValue::refresh);
    rows
}

fn lines(servers: &[ServerSnapshot], options: side::ListOptions) -> (Shown, Rows<Line>) {
    let list = side::build(servers, &options);
    let labels: Vec<SharedString> = servers
        .iter()
        .map(|server| server.label.to_string().into())
        .collect();
    let mut rows = Rows::with_capacity(list.rows.len());
    let single = (servers.len() == 1).then_some(0);
    let mut open = None;
    for (index, row) in list.rows.iter().enumerate() {
        if open.is_none() && row.open_chat() {
            open = Some(index);
        }
        let mut line = Line {
            row: row.clone(),
            label: SharedString::default(),
            providers: Providers::empty(),
            hidden: Vec::new(),
        };
        let own = match &row.body {
            side::RowBody::Thread(thread) => Some(&thread.chat.server),
            side::RowBody::Workspace(workspace) => Some(&workspace.server),
            side::RowBody::Fold(fold) => Some(&fold.server),
            _ => None,
        };
        let place = |server: &ServerKey| servers.iter().position(|known| known.key == *server);
        if let Some(at) = own.and_then(|server| single.or_else(|| place(server))) {
            line.label = labels[at].clone();
            let config = servers[at].config.as_deref();
            match &row.body {
                side::RowBody::Thread(thread) => {
                    line.providers = Providers::from_config(config, &thread.accounts);
                }
                side::RowBody::Fold(fold) => {
                    let hidden = fold.hidden.iter();
                    line.hidden = hidden
                        .map(|alike| Providers::from_config(config, &alike.accounts))
                        .collect();
                }
                _ => {}
            }
        }
        rows.insert(row.key.clone().into(), line);
    }
    (
        Shown {
            options,
            list: Rc::new(list),
            open,
        },
        rows,
    )
}

struct Shown {
    options: side::ListOptions,
    list: Rc<side::List>,
    open: Option<usize>,
}

/// A draft's first line cannot affect its position. Every other option can.
fn previews(mut before: SidebarOptions, now: &SidebarOptions) -> Option<Vec<usize>> {
    let mut edits = Vec::new();
    for (at, (old, new)) in before.drafts.iter_mut().zip(&now.drafts).enumerate() {
        if old.preview != new.preview {
            edits.push(at);
            old.preview.clone_from(&new.preview);
        }
    }
    (before == *now).then_some(edits)
}

impl Shown {
    fn previews(
        &mut self,
        rows: &mut Rows<Line>,
        now: &SidebarOptions,
        edits: &[usize],
    ) -> ListChange {
        let mut change = ListChange::default();
        for &at in edits {
            let draft = &mut self.options.drafts[at];
            draft.preview.clone_from(&now.drafts[at].preview);
            let key = format!("draft:{}", draft.key);
            // A closed folder or a filter can leave this draft out of the list.
            let Some((index, key, line)) = rows.get_full_mut(key.as_str()) else {
                continue;
            };
            let shown = &mut Rc::make_mut(&mut self.list).rows[index];
            for row in [&mut line.row, shown] {
                if let side::RowBody::Draft(row) = &mut row.body {
                    row.preview.clone_from(&draft.preview);
                }
            }
            change.changed.push(key.clone());
        }
        change
    }
}

/// Read positions and rows together, including changes whose splice has not reached TSX yet.
fn navigate<T: Default>(go: impl FnOnce(&Shown, &Rows<Line>) -> T) -> T {
    ROWS.with(|rows| {
        rows.with(|rows| {
            SHOWN.with_borrow(|shown| {
                shown
                    .as_ref()
                    .map(|list| go(list, rows))
                    .unwrap_or_default()
            })
        })
    })
}

/// The list as it is now, with the options it was made with.
fn shown() -> (side::ListOptions, Rc<side::List>) {
    // Reads it when nobody did yet, or when it changed while nobody listened.
    ROWS.with(|rows| rows.row(""));
    SHOWN
        .with_borrow(|shown| {
            shown
                .as_ref()
                .map(|shown| (shown.options.clone(), Rc::clone(&shown.list)))
        })
        .unwrap_or_else(|| {
            let options = CHOICES.with_borrow(|choices| choices.list(now()));
            (options, Rc::default())
        })
}

#[derive(Debug, Clone, PartialEq)]
struct Project {
    row: SidebarProject,
    places: Vec<Place>,
}

fn read_projects(client: &Client) -> Rows<Project> {
    entries(&snapshots(client))
        .iter()
        .map(|entry| {
            let places = shape::places(entry);
            let row = SidebarProject::new(entry, &places);
            (row.key.clone(), Project { row, places })
        })
        .collect()
}

/// The projects someone can choose.
fn entries(servers: &[ServerSnapshot]) -> Vec<side::ProjectEntry> {
    let (grouping, order, manual) = CHOICES.with_borrow(|choices| {
        (
            shape::project_grouping(choices.grouping, &choices.grouping_rules),
            choices.order(),
            choices.manual(),
        )
    });
    let mut entries = side::projects(servers, &grouping, order, &manual);
    entries.retain(|entry| !entry.archived && !entry.scratch);
    entries
}

/// A saved grouping can change which checkout a key means while the server is answering.
fn apply_picture(
    rows: &mut Rows<Project>,
    asked: &Project,
    picture: pictures::Picture,
) -> ListChange {
    let mut change = ListChange::default();
    let Some(now) = rows.get_mut(&asked.row.key) else {
        return change;
    };
    if now.places != asked.places || now.row.members != asked.row.members || now.row.icon.is_some()
    {
        return change;
    }
    if now.row.picture != picture.url || now.row.picture_open != picture.open {
        now.row.picture = picture.url;
        now.row.picture_open = picture.open;
        change.changed.push(asked.row.key.clone());
    }
    change
}

fn show_picture(asked: &Project) {
    let picture = pictures::known(&asked.places);
    PROJECTS.with(|projects| projects.update(|rows| apply_picture(rows, asked, picture)));
}

fn connected() -> Result<Arc<Client>, String> {
    live::client().ok_or_else(|| "Not connected to a server.".to_owned())
}

/// Sends commands: at once, so that the list shows all of them, or each after the one before.
/// Gives the first reason one was refused.
async fn send(commands: side::Commands, in_order: bool) -> Result<(), String> {
    let client = connected()?;
    if in_order {
        // The server never heard of what these take back.
        let mut done = HashSet::new();
        for (chat, command) in commands {
            if done.contains(&chat) {
                continue;
            }
            let answer = client.thread_command(chat.clone(), command).await;
            if answer.map_err(|error| error.to_string())?.cancelled {
                done.insert(chat);
            }
        }
        return Ok(());
    }
    let sent: Vec<_> = commands
        .into_iter()
        .map(|(chat, command)| client.thread_command(chat, command))
        .collect();
    let mut refused = None;
    for answer in sent {
        if let Err(error) = answer.await {
            refused.get_or_insert_with(|| error.to_string());
        }
    }
    refused.map_or(Ok(()), Err)
}

/// Does a plan, and keeps what takes it back as `step`.
async fn carry_out(plan: side::Plan, step: u32) -> Result<(), String> {
    if !plan.undo.is_empty() {
        UNDO.with_borrow_mut(|steps| {
            steps.truncate(STEPS - 1);
            steps.push_front((step, plan.undo));
        });
    }
    send(plan.commands, plan.in_order).await
}

/// Takes chats back to where they were: each on its own, one command after the other. A refusal
/// ends only that chat's way back.
async fn take_back(commands: side::Commands) -> Result<(), String> {
    let client = connected()?;
    let now = now();
    let mut chats: Vec<(ChatKey, VecDeque<ThreadCommand>)> = Vec::new();
    for (chat, command) in commands {
        // The time it slept until has come: it wakes instead.
        let over =
            matches!(&command, ThreadCommand::Snooze { until, .. } if until.epoch_millis() <= now);
        match chats.last_mut() {
            Some((known, _)) if *known == chat && over => {}
            Some((known, rest)) if *known == chat => rest.push_back(command),
            _ => {
                let first = if over {
                    ThreadCommand::Unsnooze
                } else {
                    command
                };
                chats.push((chat, VecDeque::from([first])));
            }
        }
    }
    let mut refused = None;
    while !chats.is_empty() {
        let sent: Vec<_> = chats
            .drain(..)
            .filter_map(|(chat, mut rest)| {
                let answer = client.thread_command(chat.clone(), rest.pop_front()?);
                Some((chat, rest, answer))
            })
            .collect();
        for (chat, rest, answer) in sent {
            match answer.await {
                Ok(_) => chats.push((chat, rest)),
                Err(error) => {
                    refused.get_or_insert_with(|| error.to_string());
                }
            }
        }
    }
    refused.map_or(Ok(()), Err)
}

fn missing(what: &str) -> String {
    format!("The app asked for this without {what}.")
}

fn plan(chats: &[SidebarChat], action: &SidebarAction) -> Result<side::Plan, String> {
    let servers = snapshots(&*connected()?);
    let chats: Vec<ChatKey> = chats.iter().map(ChatKey::from).collect();
    let new_id = vanish_client::new_id();
    let act = match action.verb {
        SidebarVerb::Pin => side::Act::Pin,
        SidebarVerb::Unpin => side::Act::Unpin,
        SidebarVerb::Settle => side::Act::Settle,
        SidebarVerb::Unsettle => side::Act::Unsettle,
        SidebarVerb::Snooze => {
            side::Act::Snooze(whole(action.until.ok_or_else(|| missing("a time"))?))
        }
        SidebarVerb::Wake => side::Act::Wake,
        SidebarVerb::DismissWoke => side::Act::SeeWoke,
        SidebarVerb::MarkUnread => side::Act::MarkUnread,
        SidebarVerb::Rename => {
            side::Act::Rename(action.title.as_deref().ok_or_else(|| missing("a title"))?)
        }
        SidebarVerb::Retitle => side::Act::Retitle,
        SidebarVerb::Archive => side::Act::Archive,
        SidebarVerb::Unarchive => side::Act::Unarchive,
        SidebarVerb::Delete => side::Act::Delete,
        SidebarVerb::Group => match (&action.group, &action.name) {
            (Some(group), _) => side::Act::Join(group),
            (None, Some(name)) => side::Act::AddTo {
                name,
                new_id: &new_id,
            },
            (None, None) => return Err(missing("a group")),
        },
        SidebarVerb::Ungroup => side::Act::Leave,
        SidebarVerb::AutoSettle => side::Act::AutoSettle(true),
        SidebarVerb::NeverSettle => side::Act::AutoSettle(false),
    };
    Ok(side::act(&servers, &chats, now(), act))
}

/// The heading under a row's key.
fn heading(key: &str) -> Option<side::GroupRow> {
    let (_, list) = shown();
    list.rows.iter().find_map(|row| match &row.body {
        side::RowBody::Group(group) if &*row.key == key => Some(group.clone()),
        _ => None,
    })
}

/// The list of projects and threads.
#[module]
pub struct Sidebar;

#[module]
impl Sidebar {
    /// The key of every row, from top to bottom.
    pub fn keys() -> Vec<SharedString> {
        ROWS.with(LiveList::keys)
    }

    /// One row, or null when it is not in the list.
    pub fn row(key: String) -> Option<SidebarRow> {
        ROWS.with(|rows| rows.row(&key)).map(|line| {
            let hidden = line.hidden.iter().map(Providers::to_vec);
            SidebarRow::new(&line.row, line.label, line.providers.to_vec(), hidden)
        })
    }

    /// A numbered shortcut.
    pub fn jump(number: u32) -> Option<SidebarDestination> {
        let number = u8::try_from(number).ok()?;
        navigate(|shown, _| {
            shown
                .list
                .jump(number)
                .and_then(SidebarDestination::from_row)
        })
    }

    /// The next or previous thread or draft.
    pub fn step(previous: bool) -> Option<SidebarDestination> {
        navigate(|shown, _| {
            shown
                .list
                .step(shown.open, previous)
                .and_then(SidebarDestination::from_row)
        })
    }

    /// The row that receives the keyboard focus.
    pub fn focus(key: String, direction: SidebarDirection) -> Option<SharedString> {
        navigate(|shown, rows| {
            let at = || rows.get_index_of(key.as_str());
            let row = match direction {
                SidebarDirection::Home => shown.list.adjacent(None, false),
                SidebarDirection::End => shown.list.adjacent(None, true),
                SidebarDirection::Up => shown.list.adjacent(Some(at()?), true),
                SidebarDirection::Down => shown.list.adjacent(Some(at()?), false),
                SidebarDirection::Parent => shown.list.parent(at()?),
            };
            row.map(|row| row.key.clone().into())
        })
    }

    /// The keys of threads selected between the anchor and this row.
    pub fn thread_range(from: String, to: String) -> Vec<SharedString> {
        navigate(|shown, rows| {
            let Some(to) = rows.get_index_of(to.as_str()) else {
                return Vec::new();
            };
            let from = rows.get_index_of(from.as_str());
            shown
                .list
                .thread_range(from, to)
                .map(|row| row.key.clone().into())
                .collect()
        })
    }

    /// Hears how the list changes.
    pub fn on_change(#[args(change)] listener: Callback<ListChange>) -> Stop {
        ROWS.with(|rows| rows.on_change(listener))
    }

    /// The list as a whole.
    pub fn summary() -> SidebarSummary {
        SUMMARY.with(LiveValue::now)
    }

    /// Hears every later summary.
    pub fn on_summary(#[args(summary)] listener: Callback<SidebarSummary>) -> Stop {
        SUMMARY.with(|summary| summary.on_change(listener))
    }

    /// The projects someone can choose, in the order of the list.
    pub fn projects() -> Vec<SidebarProject> {
        PROJECTS.with(|projects| {
            projects.with(|rows| rows.values().map(|project| project.row.clone()).collect())
        })
    }

    /// One project, or null when it is not in the list.
    pub fn project(key: String) -> Option<SidebarProject> {
        PROJECTS.with(|projects| {
            projects.with(|rows| rows.get(key.as_str()).map(|project| project.row.clone()))
        })
    }

    /// Hears which projects changed and how their order changed.
    pub fn on_projects(#[args(change)] listener: Callback<ListChange>) -> Stop {
        PROJECTS.with(|projects| projects.on_change(listener))
    }

    /// Asks for the picture a project brings along, when that is open.
    pub async fn look_for_picture(project: String) {
        let Some(asked) = PROJECTS.with(|projects| projects.row(&project)) else {
            return;
        };
        if asked.row.picture_open && asked.row.icon.is_none() {
            pictures::look_for(&asked.places).await;
            show_picture(&asked);
        }
    }

    /// The picture of a project did not load.
    pub fn picture_failed(project: String) {
        if let Some(asked) = PROJECTS.with(|projects| projects.row(&project))
            && asked.row.picture.is_some()
        {
            pictures::failed(&asked.places);
            show_picture(&asked);
        }
    }

    /// Lists by other choices from now on.
    pub fn set_options(options: SidebarOptions) {
        let before = CHOICES.replace(options);
        let (edits, projects) = CHOICES.with_borrow(|now| {
            let projects = before.grouping != now.grouping
                || before.grouping_rules != now.grouping_rules
                || before.project_order != now.project_order
                || before.manual_order != now.manual_order;
            (previews(before, now), projects)
        });
        if let Some(edits) = edits {
            if !edits.is_empty() {
                ROWS.with(|rows| {
                    rows.update(|rows| {
                        SHOWN.with_borrow_mut(|shown| {
                            let Some(shown) = shown else {
                                return ListChange::default();
                            };
                            CHOICES.with_borrow(|now| shown.previews(rows, now, &edits))
                        })
                    })
                });
            }
        } else {
            ROWS.with(LiveList::refresh);
        }
        if projects {
            PROJECTS.with(LiveList::refresh);
        }
    }

    /// Lists again because the time a summary named has come.
    pub fn tick() {
        ROWS.with(LiveList::refresh);
    }

    /// What a menu over these threads has to know; null when all of them are gone.
    pub fn menu(chats: Vec<SidebarChat>) -> Option<SidebarMenu> {
        let servers = snapshots(&*live::client()?);
        let chats: Vec<ChatKey> = chats.iter().map(ChatKey::from).collect();
        side::menu(&servers, &chats, now()).map(Into::into)
    }

    /// Leaves the chat, draft and native conversation ready for a later message.
    pub async fn release_session(chat: SidebarChat, after: String) -> Result<(), String> {
        let client = connected()?;
        side::release_session(&client, &ChatKey::from(&chat), &after).await
    }

    /// Moves a thread to a project of its server. The conversation goes along, files stay in their
    /// folder.
    pub async fn move_to_project(
        server: String,
        thread: String,
        project: String,
    ) -> Result<(), String> {
        let input = drop::move_to(&thread.into(), &project.into())
            .ok_or("The thread or the project is not there any more.")?;
        live::command(|client| {
            client.call::<methods::ThreadsMoveWorkspace>(ServerKey::new(server), &input)
        })
        .await
        .map(|_| ())
    }

    /// The computers a thread could go on on, and why not on some of them.
    pub fn places(
        server: String,
        thread: String,
        #[args(review)] listener: Callback<ComposerHandoffAsk>,
        run: Option<String>,
    ) -> Stop {
        let Some(client) = live::client() else {
            live::tell(
                &listener,
                ComposerHandoffAsk::from(Some(HandoffReview {
                    problem: Some("The client has stopped.".to_owned()),
                    ..Default::default()
                })),
            );
            return Stop::new(|| {});
        };
        let options = handoff_options(&client, ChatKey::new(ServerKey::new(server), thread));
        let check = live::keep_running(async move {
            options
                .show(run.as_deref(), |review| {
                    live::tell(&listener, ComposerHandoffAsk::from(Some(review)));
                })
                .await;
        });
        Stop::new(move || check.cancel())
    }

    /// Starts to move a thread to another computer, with its conversation and its files. The
    /// thread itself tells how that goes.
    pub async fn move_away(
        server: String,
        thread: String,
        selection: String,
        stop_first: Option<bool>,
        continuation_prompt: Option<String>,
        preview_revision: Option<String>,
    ) -> Result<(), String> {
        let thread_id = contracts::ThreadId::new(thread).map_err(|error| error.to_string())?;
        if let Some(stop_first) = stop_first {
            let mut input = scheduled_move(thread_id, &selection, stop_first)?;
            input.continuation_prompt = continuation_prompt;
            input.preview_revision = preview_revision;
            return live::command(|client| {
                client.call::<methods::ThreadHandoffSchedule>(ServerKey::new(server), &input)
            })
            .await
            .map(drop);
        }
        let target: contracts::ThreadHandoffTarget =
            contracts::json::from_str(&selection).map_err(|error| error.to_string())?;
        let input = contracts::ThreadHandoffStartInput {
            thread_id,
            continuation_prompt,
            preview_revision,
            environment_id: target.environment_id.clone(),
            project_id: target.project.as_ref().map(|project| project.id.clone()),
            target: Some(target),
            turn_item_id: None,
        };
        live::command(|client| {
            client.call::<methods::ThreadHandoffStart>(ServerKey::new(server), &input)
        })
        .await
        .map(|_| ())
    }

    /// Makes a project of the folder in which a thread without one works.
    pub async fn become_project(server: String, thread: String) -> Result<(), String> {
        let input = serde_json::json!({ "threadId": thread }).to_string();
        let input: contracts::ProjectCreateFromThreadInput = contracts::json::from_str(&input)
            .map_err(|error: serde_json::Error| error.to_string())?;
        live::command(|client| {
            client.call::<methods::ProjectsCreateFromThread>(ServerKey::new(server), &input)
        })
        .await
        .map(|_| ())
    }

    /// The hover card of a thread; null when it is gone.
    pub fn details(server: String, thread: String) -> Option<SidebarDetails> {
        let servers = snapshots(&*live::client()?);
        let grouping = CHOICES.with_borrow(|choices| choices.list(0).grouping);
        let chat = ChatKey::new(ServerKey::new(server), thread.as_str());
        side::details(&servers, &chat, &grouping).map(Into::into)
    }

    /// The snooze menu of a server. `utc_offset` is in minutes.
    pub fn snoozes(server: String, utc_offset: i32, hour24: bool) -> Vec<SidebarSnooze> {
        let settings = live::client()
            .and_then(|client| client.server(&ServerKey::new(server)))
            .and_then(|server| server.config.clone());
        let Some(config) = settings else {
            return Vec::new();
        };
        let zone = snooze::Zone {
            utc_offset,
            clock: if hour24 {
                snooze::Clock::TwentyFourHours
            } else {
                snooze::Clock::TwelveHours
            },
        };
        snooze::presets(now(), zone, &config.settings.snooze_presets)
            .into_iter()
            .map(Into::into)
            .collect()
    }

    /// Does something with threads. The list shows it at once and takes back what is refused.
    /// `step` names it for `undo`.
    pub async fn run(
        chats: Vec<SidebarChat>,
        action: SidebarAction,
        step: u32,
    ) -> Result<(), String> {
        carry_out(plan(&chats, &action)?, step).await
    }

    /// Takes back what a step did to these threads, exactly as it was before.
    pub async fn undo(step: u32, chats: Vec<SidebarChat>) -> Result<(), String> {
        let chats: HashSet<ChatKey> = chats.iter().map(ChatKey::from).collect();
        let found = UNDO.with_borrow_mut(|steps| {
            let at = steps.iter().position(|(known, _)| *known == step)?;
            steps.remove(at)
        });
        let (_, mut commands) = found.unwrap_or_default();
        commands.retain(|(chat, _)| chats.contains(chat));
        take_back(commands).await
    }

    /// The chat to show once these left the list; null starts a new one. Ask before the action.
    pub fn next(parked: Vec<SidebarChat>) -> Option<SidebarChat> {
        let (options, list) = shown();
        let parked: Vec<ChatKey> = parked.iter().map(ChatKey::from).collect();
        side::after_parking(&list, &parked, options.open.as_ref()?)
            .as_ref()
            .map(Into::into)
    }

    /// Where a drop of one row on another would land; null where it would change nothing.
    pub fn drop_target(dragged: String, over: String, lower: bool) -> Option<SidebarDrop> {
        let servers = snapshots(&*live::client()?);
        let (options, list) = shown();
        let drag = drop::Drag {
            dragged: &dragged,
            over: &over,
            lower,
        };
        drop::target(&servers, &options, &list, drag).map(Into::into)
    }

    /// Drops a row there. `step` names it for `undo`.
    pub async fn drop(dragged: String, over: String, lower: bool, step: u32) -> Result<(), String> {
        let plan = {
            let servers = snapshots(&*connected()?);
            let (options, list) = shown();
            let drag = drop::Drag {
                dragged: &dragged,
                over: &over,
                lower,
            };
            drop::commands(&servers, &options, &list, drag)
        };
        carry_out(plan, step).await
    }

    /// The order of the projects after one was dropped on another, for `manualOrder`; null
    /// where it cannot go.
    pub fn drop_project(dragged: String, over: String, lower: bool) -> Option<Vec<SharedString>> {
        let servers = snapshots(&*live::client()?);
        let (options, _) = shown();
        let drag = drop::Drag {
            dragged: &dragged,
            over: &over,
            lower,
        };
        let order = drop::folder(&servers, &options, drag)?;
        Some(order.into_iter().map(Into::into).collect())
    }

    /// The order of the workspaces after one was dropped on another, for `workspaceOrder`; null
    /// where it cannot go.
    pub fn drop_workspace(dragged: String, over: String, lower: bool) -> Option<Vec<SharedString>> {
        let (options, list) = shown();
        let drag = drop::Drag {
            dragged: &dragged,
            over: &over,
            lower,
        };
        let order = drop::workspace(&options, &list, drag)?;
        Some(order.into_iter().map(Into::into).collect())
    }

    /// Whether every thread under a group's heading can be snoozed now. `key` is the row's.
    pub fn can_snooze_group(key: String) -> bool {
        let (Some(client), Some(heading)) = (live::client(), heading(&key)) else {
            return false;
        };
        groups::can_snooze(&snapshots(&client), &heading, now())
    }

    /// Does something with the threads under a group's heading. `key` is the row's, `step`
    /// names it for `undo`.
    pub async fn run_group(
        key: String,
        verb: SidebarGroupVerb,
        until: Option<f64>,
        step: u32,
    ) -> Result<(), String> {
        let servers = snapshots(&*connected()?);
        // The group is gone: there is nothing left to do.
        let Some(heading) = heading(&key) else {
            return Ok(());
        };
        let (options, _) = shown();
        let now = now();
        let plan = match verb {
            SidebarGroupVerb::Pin => groups::pin(&servers, &options.hidden_servers, &heading, now),
            SidebarGroupVerb::Settle => groups::settle(&servers, &heading, now),
            SidebarGroupVerb::Snooze => {
                let until = whole(until.ok_or_else(|| missing("a time"))?);
                groups::snooze(&servers, &heading, now, until)
            }
            SidebarGroupVerb::Wake => groups::wake(&servers, &heading, now),
            SidebarGroupVerb::Dissolve => groups::dissolve(&servers, &heading.group),
        };
        carry_out(plan, step).await
    }

    /// Gives a group a name and an icon; without one it has none.
    pub async fn edit_group(
        key: String,
        name: String,
        icon: Option<SidebarMark>,
    ) -> Result<(), String> {
        let servers = snapshots(&*connected()?);
        let Some(heading) = heading(&key) else {
            return Ok(());
        };
        let icon = icon.map(|icon| icon.chosen()).transpose()?;
        let commands = groups::edit(&servers, &heading.group, &name, icon);
        send(commands, false).await
    }

    /// Why what was typed is no icon, in words; null when it is one.
    pub fn icon_problem(icon: SidebarMark) -> Option<String> {
        icon.chosen().err()
    }

    /// The threads a query finds, best first, with what `search_messages` brought for it.
    pub fn search(query: String) -> Vec<SidebarHit> {
        let Some(client) = live::client() else {
            return Vec::new();
        };
        let (options, _) = shown();
        MESSAGES_FOUND.with_borrow(|messages| {
            let messages = search::Messages {
                query: &messages.query,
                found: &messages.found,
            };
            search::search(&snapshots(&client), &options, &query, messages)
                .into_iter()
                .take(HITS)
                .map(Into::into)
                .collect()
        })
    }

    /// The threads with the latest activity, newest first.
    pub fn recent(count: u32) -> Vec<SidebarHit> {
        let Some(client) = live::client() else {
            return Vec::new();
        };
        let (options, _) = shown();
        search::recent(&snapshots(&client), &options, count as usize)
            .into_iter()
            .map(Into::into)
            .collect()
    }

    /// The chat last visited in this project, falling back to its latest activity.
    pub fn latest(project: String) -> Option<SidebarChat> {
        let client = live::client()?;
        let (options, _) = shown();
        search::last_in_project(&snapshots(&client), &options, &project)
            .as_ref()
            .map(SidebarChat::from)
    }

    /// Keys of the projects a query finds, best first; all of them for an empty one.
    pub fn search_projects(query: String) -> Vec<String> {
        let Some(client) = live::client() else {
            return Vec::new();
        };
        let servers = snapshots(&client);
        let entries = entries(&servers);
        search::projects(&servers, &entries, &query)
            .into_iter()
            .map(|at| entries[at].key.to_string())
            .collect()
    }

    /// The places of the names a query finds, best first; all of them for an empty one.
    pub fn rank(query: String, names: Vec<SidebarName>) -> Vec<u32> {
        let names: Vec<_> = names
            .iter()
            .map(|item| (item.name.as_str(), item.words.iter().collect()))
            .collect();
        search::names(&names, &query)
            .into_iter()
            .filter_map(|at| u32::try_from(at).ok())
            .collect()
    }

    /// Whether the servers have to be asked for a query.
    pub fn searches_messages(query: String) -> bool {
        search::needs_messages(&query)
    }

    /// Asks every server for a query in its messages; then `search` knows them. False when a
    /// later search took its place.
    pub async fn search_messages(query: String) -> Result<bool, String> {
        let client = connected()?;
        let mine = SEARCHES.get() + 1;
        SEARCHES.set(mine);
        let input = contracts::OrchestrationV2SearchThreadsInput {
            query: query.trim().to_owned(),
            limit: Some(MESSAGES),
            project_ids: None,
        };
        let asked: Vec<_> = client
            .servers()
            .iter()
            .filter(|server| server.connection.phase == Phase::Connected)
            .map(|server| {
                let answer = client.call::<methods::SearchThreads>(server.key.clone(), &input);
                (server.key.clone(), answer)
            })
            .collect();
        let mut found = Vec::new();
        let mut refused = None;
        for (server, answer) in asked {
            match answer.await {
                Ok(result) => {
                    found.extend(result.matches.into_iter().map(|at| (server.clone(), at)));
                }
                Err(error) => {
                    refused.get_or_insert_with(|| error.to_string());
                }
            }
        }
        if SEARCHES.get() != mine {
            return Ok(false);
        }
        MESSAGES_FOUND.set(Messages { query, found });
        refused.map_or(Ok(true), Err)
    }

    /// Keeps a project at the top on every server that has it, or lets it go.
    pub async fn set_project_pinned(key: String, pinned: bool) -> Result<(), String> {
        let client = connected()?;
        let servers = snapshots(&client);
        let mut asked = Vec::new();
        for entry in entries(&servers) {
            if *entry.key != *key {
                continue;
            }
            for member in entry.members {
                let change = serde_json::json!({
                    "type": "project.update",
                    "commandId": &*vanish_client::new_id(),
                    "projectId": &*member.project,
                    "pinned": pinned,
                });
                let change: contracts::ProjectMutation =
                    contracts::json::from_str(&change.to_string())
                        .map_err(|error| error.to_string())?;
                asked.push(client.call::<methods::ProjectsMutate>(member.server, &change));
            }
        }
        let mut refused = None;
        for answer in asked {
            if let Err(error) = answer.await {
                refused.get_or_insert_with(|| error.to_string());
            }
        }
        refused.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::shape::SidebarUnsent;
    use super::*;

    #[test]
    fn editing_preview_text_changes_only_the_draft_that_is_listed() {
        let draft = |server: &str| SidebarUnsent {
            key: format!("new/{server}/one"),
            server: server.into(),
            project_id: Some("one".into()),
            worktree: None,
            new_worktree: false,
            preview: "1 attachment".into(),
            created_at: 20.0,
        };
        let mut choices = SidebarOptions {
            drafts: vec![draft("hidden"), draft("here"), draft("there")],
            hidden_servers: vec!["hidden".into()],
            by_project: false,
            ..Default::default()
        };
        let (mut shown, mut rows) = lines(&[], choices.list(20));
        let list = Rc::as_ptr(&shown.list);
        for text in ["the first line", "🌱", "2 attachments"] {
            let before = choices.clone();
            for draft in &mut choices.drafts[..2] {
                draft.preview = text.into();
            }
            let edits = previews(before, &choices).unwrap();
            let change = shown.previews(&mut rows, &choices, &edits);
            assert!(change.splices.is_empty());
            assert_eq!(change.changed.len(), 1);
            assert_eq!(&*change.changed[0], "draft:new/here/one");
            assert_eq!(Rc::as_ptr(&shown.list), list);
            let (fresh, rebuilt) = lines(&[], choices.list(20));
            assert_eq!(rows, rebuilt);
            assert_eq!(shown.list, fresh.list);
            assert_eq!(shown.options, fresh.options);
        }
        let before = choices.clone();
        choices.drafts[1].worktree = Some("a different folder".into());
        assert!(previews(before, &choices).is_none());
        let before = choices.clone();
        choices.drafts.remove(0);
        assert!(previews(before, &choices).is_none());
    }

    #[test]
    fn only_the_same_project_with_the_same_picture_source_gets_an_answer() {
        let project = |key: &str| Project {
            row: SidebarProject {
                hint: None,
                chat_count: None,
                key: key.to_owned().into(),
                title: "Test".into(),
                members: vec![shape::SidebarMember {
                    server: "here".into(),
                    id: key.into(),
                    path: "/checkout".into(),
                }],
                icon: None,
                pinned: false,
                picture: None,
                picture_open: true,
            },
            places: vec![Place {
                server: ServerKey::new("here"),
                folder: "/checkout".into(),
                chosen: None,
            }],
        };
        let mut rows: Rows<_> = (0..500)
            .map(|i| {
                let item = project(&i.to_string());
                (item.row.key.clone(), item)
            })
            .collect();
        let asked = rows["22"].clone();
        let answer = |rows: &mut Rows<Project>| {
            apply_picture(
                rows,
                &asked,
                pictures::Picture {
                    url: Some("test picture".into()),
                    open: false,
                },
            )
        };
        rows.move_index(22, 400);
        let change = answer(&mut rows);
        assert!(change.splices.is_empty());
        assert_eq!(change.changed, std::slice::from_ref(&asked.row.key));
        assert_eq!(
            rows.values()
                .filter(|row| row.row.picture.is_some())
                .count(),
            1
        );
        assert_eq!(answer(&mut rows), ListChange::default());
        let current = rows.get_mut("22").unwrap();
        *current = asked.clone();
        current.row.members[0].id = "replacement".into();
        assert_eq!(answer(&mut rows), ListChange::default());
        let current = rows.get_mut("22").unwrap();
        *current = asked.clone();
        current.places[0].chosen = Some("new icon".into());
        assert_eq!(answer(&mut rows), ListChange::default());
        assert!(rows["22"].row.picture.is_none());
        rows.shift_remove("22");
        assert_eq!(answer(&mut rows), ListChange::default());
    }
}
