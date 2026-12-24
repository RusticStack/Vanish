//! MCP servers: the ones Vanish gives every agent, the sign-ins it holds for them, and the ones
//! that agents bring along. The words and rules are in `vanish_client::settings::mcp`.
//!
//! The server is asked about them when a page opens, when a setting changes that its answer depends
//! on, and when the user wants to know again.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    AgentMcpServer, Empty, McpGatewayServer, McpGatewayServerInput, McpGatewayServers,
    McpGatewayServersInput, McpGatewaySignInCompleteInput, McpGatewaySignOutInput,
    McpStartupFailureDefinedBy, McpStartupFailureSignIn, ProjectId, ProviderMcpSignInCompleteInput,
    ProviderMcpSignInStartInput, methods,
};
use vanish_client::settings::mcp;
use vanish_client::{Changes, Client, Pending, Phase, ServerKey};

use super::area::{self, Area, At, config};
use crate::live::{self, Listening};

const NOT_CONNECTED: &str = "Not connected to a server.";

/// Where a server stands on the page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum McpGroup {
    /// Vanish holds a sign-in for it.
    SignedIn,
    /// It takes a sign-in and has none.
    NeedsSignIn,
    /// Everything else.
    #[default]
    Other,
}

/// How a note is meant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum McpTone {
    /// It works.
    #[default]
    Ready,
    /// It is not in use.
    Muted,
    /// It works in part.
    Warning,
    /// It does not work.
    Error,
}

/// What there is to say about a server.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct McpNote {
    /// In two words.
    pub label: String,
    /// In a sentence.
    pub detail: String,
    /// How it is meant.
    pub tone: McpTone,
}

/// A server that agents get from Vanish.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct McpServerRow {
    /// Its name, which no other one here has.
    pub name: String,
    /// Its address, or the command that starts it.
    pub address: String,
    /// It is a program, not an address.
    pub command: bool,
    /// The heading it stands under.
    pub group: McpGroup,
    /// Null when the heading says it all.
    pub note: Option<McpNote>,
    /// A sign-in can start now.
    pub can_sign_in: bool,
    /// It did not answer.
    pub unreachable: bool,
    /// Turned off in the settings.
    pub off: bool,
    /// Whether it starts with every Claude session; null where there is no such choice.
    pub eager: Option<bool>,
}

impl From<mcp::Row> for McpServerRow {
    fn from(row: mcp::Row) -> Self {
        Self {
            name: row.name,
            address: row.address,
            command: row.command,
            group: match row.group {
                mcp::Group::SignedIn => McpGroup::SignedIn,
                mcp::Group::NeedsSignIn => McpGroup::NeedsSignIn,
                mcp::Group::Other => McpGroup::Other,
            },
            note: row.note.map(|note| McpNote {
                label: note.label.to_owned(),
                detail: note.detail.to_owned(),
                tone: match note.tone {
                    mcp::Tone::Ready => McpTone::Ready,
                    mcp::Tone::Muted => McpTone::Muted,
                    mcp::Tone::Warning => McpTone::Warning,
                    mcp::Tone::Error => McpTone::Error,
                },
            }),
            can_sign_in: row.can_sign_in,
            unreachable: row.unreachable,
            off: row.off,
            eager: row.eager,
        }
    }
}

/// What can be done with a server that an agent brings along.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum FoundState {
    /// It can be added.
    #[default]
    New,
    /// Vanish has it.
    Added,
    /// Agents in Vanish do not load it.
    Off,
    /// Vanish cannot run it.
    Unsupported,
}

/// A server that agents load from their own configuration.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct FoundServer {
    /// The agent's name for it.
    pub name: String,
    /// Its address or its command; null when Vanish cannot run it.
    pub address: Option<String>,
    /// It is a program, not an address.
    pub command: bool,
    /// "Claude, Codex", or "Claude · harbor-api" for one that a single project has.
    pub from: String,
    /// The files that name it, one per line.
    pub files: String,
    /// The drivers of the agents; the first names in `from` are theirs, in the same order.
    pub agents: Vec<String>,
    /// What can be done with it.
    pub state: FoundState,
    /// Whether it starts with every Claude session; null where there is no such choice.
    pub eager: Option<bool>,
}

impl From<mcp::Found> for FoundServer {
    fn from(found: mcp::Found) -> Self {
        Self {
            name: found.name,
            address: found.address,
            command: found.command,
            from: found.from,
            files: found.files,
            agents: found.agents,
            state: match found.state {
                mcp::FoundState::New => FoundState::New,
                mcp::FoundState::Added => FoundState::Added,
                mcp::FoundState::Off => FoundState::Off,
                mcp::FoundState::Unsupported => FoundState::Unsupported,
            },
            eager: found.eager,
        }
    }
}

/// Where a server is defined.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum McpOrigin {
    /// In the settings of the Vanish server, for all projects.
    #[default]
    Server,
    /// In the settings of one project.
    Project,
    /// In an agent's own configuration.
    Agent,
}

impl From<McpStartupFailureDefinedBy> for McpOrigin {
    fn from(origin: McpStartupFailureDefinedBy) -> Self {
        match origin {
            McpStartupFailureDefinedBy::Settings => Self::Server,
            McpStartupFailureDefinedBy::Project => Self::Project,
            McpStartupFailureDefinedBy::Agent => Self::Agent,
        }
    }
}

impl From<McpOrigin> for McpStartupFailureDefinedBy {
    fn from(origin: McpOrigin) -> Self {
        match origin {
            McpOrigin::Server => Self::Settings,
            McpOrigin::Project => Self::Project,
            McpOrigin::Agent => Self::Agent,
        }
    }
}

/// A server that an agent could not start.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct McpFailure {
    /// Tells it from the others.
    pub key: String,
    /// The server's name.
    pub name: String,
    /// Whose agent.
    pub agent: String,
    /// The project's name, when only that one has the server.
    pub project: Option<String>,
    /// The chat whose agent waits for the sign-in.
    pub chat: Option<String>,
    /// A sign-in is what is missing.
    pub needs_sign_in: bool,
    /// Where the server is defined.
    pub origin: McpOrigin,
    /// It can be removed from here.
    pub removable: bool,
}

impl From<mcp::Failure> for McpFailure {
    fn from(failure: mcp::Failure) -> Self {
        Self {
            key: failure.key,
            name: failure.name,
            agent: failure.agent,
            project: failure.project,
            needs_sign_in: failure.chat.is_some(),
            chat: failure.chat,
            origin: failure.origin.into(),
            removable: failure.removable,
        }
    }
}

/// A tool of Vanish that Codex uses in a project without asking.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ToolApproval {
    /// Names it to `revoke`.
    pub key: String,
    /// The tool's name.
    pub tool: String,
    /// The project's name.
    pub project: String,
    /// Whose agent.
    pub agent: String,
}

/// Everything about the MCP servers of one Vanish server.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct McpState {
    /// The servers for all projects; null while they are looked at for the first time.
    pub servers: Option<Vec<McpServerRow>>,
    /// The ones that the project asked for has for itself.
    pub own: Vec<McpServerRow>,
    /// The server is looking at them now.
    pub checking: bool,
    /// Why it could not.
    pub error: Option<String>,
    /// Why the sign-ins are not used, while the gateway is off.
    pub gateway_off: Option<String>,
    /// The servers that agents bring along; null until their configurations are read.
    pub found: Option<Vec<FoundServer>>,
    /// Why those could not be read.
    pub found_error: Option<String>,
    /// The servers that agents could not start.
    pub failures: Vec<McpFailure>,
    /// The tools that need no approval any more.
    pub approvals: Vec<ToolApproval>,
}

/// An environment variable or a header in the form.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct McpVariable {
    /// Its name.
    pub name: String,
    /// What was typed, or the value when it is no secret.
    pub value: String,
    /// It is kept apart from the settings and never shown again.
    pub secret: bool,
    /// The name its secret is saved under; an empty value keeps it.
    pub saved: Option<String>,
}

/// A client that the user registered with the server's sign-in.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct McpClient {
    /// Its id.
    pub id: String,
    /// What was typed; empty keeps a saved one.
    pub secret: String,
    /// The Vanish server has a secret for it.
    pub secret_saved: bool,
    /// Who signs in, when it is not the server itself.
    pub issuer: String,
    /// Where the sign-in gets its tokens, when that is not at the issuer.
    pub token_endpoint: String,
}

/// Where a draft comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum McpDraftOrigin {
    /// Nowhere: it is a new server.
    #[default]
    New,
    /// A server of Vanish.
    Saved,
    /// An agent's own configuration.
    Agent,
}

/// A server in the form.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct McpDraft {
    /// Where it comes from.
    pub origin: McpDraftOrigin,
    /// The name of the server it was made from.
    pub source: String,
    /// Its name in Vanish.
    pub name: String,
    /// It is a program, not an address.
    pub command: bool,
    /// The program.
    pub program: String,
    /// The program's arguments, one per line.
    pub args: String,
    /// The address.
    pub url: String,
    /// The program's environment variables, or the headers for the address.
    pub variables: Vec<McpVariable>,
    /// Null when Vanish registers a client itself.
    pub client: Option<McpClient>,
    /// Settings of the agent that Vanish does not take over.
    pub dropped: Vec<String>,
}

impl From<mcp::Draft> for McpDraft {
    fn from(draft: mcp::Draft) -> Self {
        Self {
            origin: match draft.origin {
                mcp::Origin::New => McpDraftOrigin::New,
                mcp::Origin::Saved => McpDraftOrigin::Saved,
                mcp::Origin::Agent => McpDraftOrigin::Agent,
            },
            source: draft.source,
            name: draft.name,
            command: draft.command,
            program: draft.program,
            args: draft.args,
            url: draft.url,
            variables: draft
                .variables
                .into_iter()
                .map(|variable| McpVariable {
                    name: variable.name,
                    value: variable.value,
                    secret: variable.secret,
                    saved: variable.saved,
                })
                .collect(),
            client: draft.client.map(|client| McpClient {
                id: client.id,
                secret: client.secret,
                secret_saved: client.secret_saved,
                issuer: client.issuer,
                token_endpoint: client.token_endpoint,
            }),
            dropped: draft.dropped,
        }
    }
}

impl From<McpDraftOrigin> for mcp::Origin {
    fn from(origin: McpDraftOrigin) -> Self {
        match origin {
            McpDraftOrigin::New => Self::New,
            McpDraftOrigin::Saved => Self::Saved,
            McpDraftOrigin::Agent => Self::Agent,
        }
    }
}

impl From<McpDraft> for mcp::Draft {
    fn from(draft: McpDraft) -> Self {
        Self {
            origin: draft.origin.into(),
            source: draft.source,
            name: draft.name,
            command: draft.command,
            program: draft.program,
            args: draft.args,
            url: draft.url,
            variables: draft
                .variables
                .into_iter()
                .map(|variable| mcp::Variable {
                    name: variable.name,
                    value: variable.value,
                    secret: variable.secret,
                    saved: variable.saved,
                })
                .collect(),
            client: draft.client.map(|client| mcp::OAuthClient {
                id: client.id,
                secret: client.secret,
                secret_saved: client.secret_saved,
                issuer: client.issuer,
                token_endpoint: client.token_endpoint,
            }),
            dropped: draft.dropped,
        }
    }
}

/// A field of the form.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum McpField {
    /// The server's name.
    #[default]
    Name,
    /// The program.
    Program,
    /// The address.
    Url,
    /// One of the variables or headers.
    Variable,
    /// The registered client's id.
    ClientId,
    /// Who signs in.
    Issuer,
    /// Where the sign-in gets its tokens.
    TokenEndpoint,
}

/// What stops a draft from being saved.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct McpProblem {
    /// Where it is.
    pub field: McpField,
    /// Which variable; 0 for every other field.
    pub index: u32,
    /// What to do about it.
    pub text: String,
}

impl From<mcp::Problem> for McpProblem {
    fn from(problem: mcp::Problem) -> Self {
        Self {
            field: match problem.field {
                mcp::Field::Name => McpField::Name,
                mcp::Field::Program => McpField::Program,
                mcp::Field::Url => McpField::Url,
                mcp::Field::Variable => McpField::Variable,
                mcp::Field::ClientId => McpField::ClientId,
                mcp::Field::Issuer => McpField::Issuer,
                mcp::Field::TokenEndpoint => McpField::TokenEndpoint,
            },
            index: u32::try_from(problem.index).unwrap_or(u32::MAX),
            text: problem.text.to_owned(),
        }
    }
}

/// What the server said to an open page.
#[derive(Default)]
struct State {
    /// The last question about the servers; 0 when nobody asked, so also while no page is open.
    asked: u64,
    basis: Option<mcp::Basis>,
    checking: bool,
    servers: Option<McpGatewayServers>,
    own: Vec<McpGatewayServer>,
    error: Option<String>,
    found: Option<Vec<AgentMcpServer>>,
    found_error: Option<String>,
}

thread_local! {
    static PAGES: Area<State, McpState> = Area::new(
        |changes| changes.config || changes.connection || changes.projects,
        |_, _| Vec::new(),
        view,
    );
    /// The pages that were opened. Closed ones leave with the next change.
    static OPEN: RefCell<BTreeSet<At>> = const { RefCell::new(BTreeSet::new()) };
    static HEARS: RefCell<Option<Listening>> = const { RefCell::new(None) };
    static LAST: Cell<u64> = const { Cell::new(0) };
}

fn view(client: &Client, at: &At, state: &State) -> McpState {
    let Some(server) = client.server(&at.server) else {
        return McpState::default();
    };
    let Some(config) = &server.config else {
        return McpState::default();
    };
    let (settings, projects) = (&config.settings, &server.chats.projects);
    let project = at.project.as_deref();
    let rows = |project, listed: &[McpGatewayServer]| -> Vec<McpServerRow> {
        let rows = mcp::rows(settings, project, listed);
        rows.into_iter().map(McpServerRow::from).collect()
    };
    let failures = mcp::failures(settings, &config.providers, projects, project);
    let approvals = mcp::approvals(settings, projects, project);
    McpState {
        servers: state
            .servers
            .as_ref()
            .map(|listed| rows(None, &listed.servers)),
        own: match project {
            Some(_) => rows(project, &state.own),
            None => Vec::new(),
        },
        checking: state.checking,
        error: state.error.clone(),
        gateway_off: state.servers.as_ref().and_then(|listed| {
            mcp::gateway_off(listed.enabled, listed.servers.iter().chain(&state.own))
                .map(str::to_owned)
        }),
        found: state.found.as_ref().map(|servers| {
            let rows = mcp::found(settings, servers);
            rows.into_iter().map(FoundServer::from).collect()
        }),
        found_error: state.found_error.clone(),
        failures: failures.into_iter().map(McpFailure::from).collect(),
        approvals: approvals
            .into_iter()
            .map(|approval| ToolApproval {
                key: approval.key,
                tool: approval.tool,
                project: approval.project,
                agent: approval.agent,
            })
            .collect(),
    }
}

fn project_id(project: Option<String>) -> Result<Option<ProjectId>, String> {
    project
        .map(ProjectId::new)
        .transpose()
        .map_err(|error| error.to_string())
}

fn basis(client: &Client, at: &At) -> Option<mcp::Basis> {
    let server = client.server(&at.server)?;
    let config = server.config.as_ref()?;
    Some(mcp::Basis::of(&config.settings, at.project.as_deref()))
}

/// Asks about the servers. The page says at once that they are being checked and the question is on
/// its way when this returns; the future puts the answer on the page. It gives the refusal only
/// when the page keeps showing an older answer, because otherwise the page itself says it.
fn ask(at: At) -> impl Future<Output = Result<(), String>> {
    let id = LAST.get() + 1;
    LAST.set(id);
    let client = live::client();
    let basis = client.as_ref().and_then(|client| basis(client, &at));
    area::change(&PAGES, &at, |state| {
        state.asked = id;
        state.basis = basis;
        state.checking = true;
        state.error = None;
    });
    let call = |project_id| {
        let client = client.as_ref()?;
        let input = McpGatewayServersInput { project_id };
        Some(client.call::<methods::McpGatewayServers>(at.server.clone(), &input))
    };
    let all = call(None);
    let own = at
        .project
        .as_deref()
        .and_then(|project| ProjectId::new(project).ok())
        .and_then(|project| call(Some(project)));
    async move {
        let answer = answer(all, own).await;
        let mut outcome = Ok(());
        area::change(&PAGES, &at, |state| {
            // A later question is on its way, and its answer counts.
            if state.asked != id {
                return;
            }
            state.checking = false;
            match answer {
                Ok((all, own)) => {
                    state.servers = Some(all);
                    state.own = own;
                }
                Err(error) => {
                    if state.servers.is_some() {
                        outcome = Err(error.clone());
                    }
                    state.error = Some(error);
                }
            }
        });
        outcome
    }
}

async fn answer(
    all: Option<Pending<McpGatewayServers>>,
    own: Option<Pending<McpGatewayServers>>,
) -> Result<(McpGatewayServers, Vec<McpGatewayServer>), String> {
    let all = all.ok_or(NOT_CONNECTED)?;
    let all = all.await.map_err(|error| error.to_string())?;
    let own = match own {
        Some(own) => own.await.map_err(|error| error.to_string())?.servers,
        None => Vec::new(),
    };
    Ok((all, own))
}

/// Asks what the agents bring along; for the rest it is like [`ask`].
async fn ask_found(at: At) -> Result<(), String> {
    area::change(&PAGES, &at, |state| state.found_error = None);
    let answer = live::command(|client| {
        client.call::<methods::ToolsAgentMcpServers>(at.server.clone(), &Empty {})
    })
    .await;
    let mut outcome = Ok(());
    area::change(&PAGES, &at, |state| match answer {
        Ok(answer) => state.found = Some(answer.servers),
        Err(error) => {
            if state.found.is_some() {
                outcome = Err(error.clone());
            }
            state.found_error = Some(error);
        }
    });
    outcome
}

/// Asks for a page that opened. What another listener asked for is there already.
fn opened(at: At) {
    if HEARS.with_borrow(Option::is_none) {
        HEARS.set(Some(live::listen(heard)));
    }
    if area::with_state(&PAGES, &at, |state| state.asked > 0) {
        return;
    }
    OPEN.with_borrow_mut(|open| open.insert(at.clone()));
    ask_all(at);
}

/// The pages show what comes of it.
fn ask_all(at: At) {
    let servers = ask(at.clone());
    live::keep_running(async move { drop(servers.await) });
    live::keep_running(async move { drop(ask_found(at).await) });
}

fn heard(client: &Client, changes: &Changes) {
    let open: Vec<At> = OPEN.with_borrow_mut(|open| {
        open.retain(|at| area::with_state(&PAGES, at, |state| state.asked > 0));
        open.iter().cloned().collect()
    });
    for at in open {
        let Some(changed) = changes.servers.get(&at.server) else {
            continue;
        };
        let connected = client
            .server(&at.server)
            .is_some_and(|server| server.connection.phase == Phase::Connected);
        if !connected {
            continue;
        }
        let (unanswered, old) = area::with_state(&PAGES, &at, |state| {
            let unanswered = state.servers.is_none() || state.found.is_none();
            (unanswered && !state.checking, state.basis.clone())
        });
        if changed.connection && unanswered {
            ask_all(at);
        } else if changed.config && basis(client, &at) != old {
            let servers = ask(at);
            live::keep_running(async move { drop(servers.await) });
        }
    }
}

/// Asks again for every open page of a server, after a sign-in began or ended.
async fn ask_again(server: &ServerKey) {
    let open: Vec<At> = OPEN.with_borrow(|open| {
        let here = open.iter().filter(|at| at.server == *server);
        here.cloned().collect()
    });
    // All of them are asked before the first one answers.
    let asked: Vec<_> = open.into_iter().map(ask).collect();
    for answer in asked {
        // The page says when it failed.
        drop(answer.await);
    }
}

/// What the agents of a server bring along, as any of its open pages knows it.
fn found(server: &ServerKey) -> Vec<AgentMcpServer> {
    OPEN.with_borrow(|open| {
        open.iter()
            .filter(|at| at.server == *server)
            .find_map(|at| area::with_state(&PAGES, at, |state| state.found.clone()))
            .unwrap_or_default()
    })
}

async fn sign_out(server: &ServerKey, input: McpGatewaySignOutInput) -> Result<(), String> {
    live::command(|client| client.call::<methods::McpGatewaySignOut>(server.clone(), &input)).await
}

fn waiting(server: &ServerKey, name: &str, chat: &str) -> Result<McpStartupFailureSignIn, String> {
    mcp::chat_sign_in(&config(server)?.providers, name, chat)
        .ok_or_else(|| format!("The chat does not wait for a sign-in to {name} any more."))
}

/// The MCP servers that agents work with.
#[module]
pub struct Mcp;

#[module]
impl Mcp {
    /// What is known now, for all projects or for one.
    pub fn now(server: String, project: Option<String>) -> McpState {
        area::now(&PAGES, &At::new(server, project))
    }

    /// Hears every later state. The server is asked when the first listener comes.
    pub fn on_change(
        server: String,
        project: Option<String>,
        #[args(state)] listener: Callback<McpState>,
    ) -> Stop {
        let at = At::new(server, project);
        let stop = area::on_change(&PAGES, at.clone(), listener);
        opened(at);
        stop
    }

    /// Looks at the servers again, and at the configurations of the agents.
    pub async fn check(server: String, project: Option<String>) -> Result<(), String> {
        let at = At::new(server, project);
        let servers = ask(at.clone());
        let found = ask_found(at).await;
        servers.await.and(found)
    }

    /// What the form starts with: a server of Vanish, or one that an agent brings along. Null when
    /// it is gone. Saved secrets are not in it.
    pub fn draft(server: String, origin: McpDraftOrigin, source: String) -> Option<McpDraft> {
        let server = ServerKey::new(server);
        let config = config(&server).ok()?;
        let draft = mcp::draft(&config.settings, &found(&server), origin.into(), &source);
        draft.map(McpDraft::from)
    }

    /// The first thing that stops a draft from being saved.
    pub fn problem(server: String, draft: McpDraft) -> Option<McpProblem> {
        let config = config(&ServerKey::new(server)).ok()?;
        mcp::problem(&config.settings, &draft.into()).map(McpProblem::from)
    }

    /// Saves a draft. A server that gets another address is signed out first.
    pub async fn save(server: String, draft: McpDraft) -> Result<(), String> {
        let server = ServerKey::new(server);
        let save = mcp::save(&config(&server)?.settings, &found(&server), &draft.into())?;
        if save.sign_out {
            let input = McpGatewaySignOutInput {
                server: save.name.clone(),
                project_id: None,
                removing_from: None,
            };
            sign_out(&server, input).await?;
            // Saving would bring back a server that somebody removed meanwhile.
            mcp::is_still_there(&config(&server)?.settings, &save.name)?;
        }
        area::save(server, save.patch).await
    }

    /// Lets agents load a server again: one of Vanish, or with `found` one of their own.
    pub async fn turn_on(server: String, name: String, found: bool) -> Result<(), String> {
        let server = ServerKey::new(server);
        let patch = if found {
            mcp::set_off(&name, false)
        } else {
            mcp::turn_on(&config(&server)?.settings, &name)?
        };
        area::save(server, patch).await
    }

    /// Starts a server with every Claude session, or only when a tool of it is used.
    pub async fn set_eager(server: String, name: String, eager: bool) -> Result<(), String> {
        area::save(ServerKey::new(server), mcp::set_eager(&name, eager)).await
    }

    /// Takes a server out of the settings and ends its sign-in, unless something else uses that. An
    /// agent's own server is turned off instead.
    pub async fn remove(
        server: String,
        project: Option<String>,
        name: String,
        origin: McpOrigin,
    ) -> Result<(), String> {
        let server = ServerKey::new(server);
        let removal = {
            let config = config(&server)?;
            mcp::removal(
                &config.settings,
                &config.providers,
                project.as_deref(),
                &name,
                origin.into(),
            )?
        };
        if let Some(input) = removal.sign_out {
            sign_out(&server, input).await?;
        }
        area::save(server, removal.patch).await
    }

    /// Starts a sign-in and gives the page to approve it on, or null when none is needed. With a
    /// `chat` its agent signs in, otherwise Vanish does.
    pub async fn sign_in(
        server: String,
        project: Option<String>,
        name: String,
        chat: Option<String>,
    ) -> Result<Option<String>, String> {
        let server = ServerKey::new(server);
        let Some(chat) = chat else {
            let input = McpGatewayServerInput {
                server: name,
                project_id: project_id(project)?,
            };
            let started = live::command(|client| {
                client.call::<methods::McpGatewaySignInStart>(server, &input)
            })
            .await?;
            return Ok(Some(started.authorization_url));
        };
        let place = waiting(&server, &name, &chat)?;
        let input = ProviderMcpSignInStartInput {
            thread_id: place.thread_id,
            provider_thread_id: place.provider_thread_id,
            server: name,
        };
        let started =
            live::command(|client| client.call::<methods::ProviderMcpSignInStart>(server, &input))
                .await?;
        Ok(started.authorization_url)
    }

    /// Ends a sign-in with the address that the browser went to after the approval.
    pub async fn finish_sign_in(
        server: String,
        project: Option<String>,
        name: String,
        chat: Option<String>,
        address: String,
    ) -> Result<(), String> {
        let server = ServerKey::new(server);
        let callback_url = address.trim().to_owned();
        if !mcp::is_answer(&callback_url) {
            return Err(
                "That address holds no answer of the sign-in page. Copy the whole address."
                    .to_owned(),
            );
        }
        if let Some(chat) = chat {
            let place = waiting(&server, &name, &chat)?;
            let input = ProviderMcpSignInCompleteInput {
                thread_id: place.thread_id,
                provider_thread_id: place.provider_thread_id,
                server: name,
                callback_url,
            };
            live::command(|client| {
                client.call::<methods::ProviderMcpSignInComplete>(server.clone(), &input)
            })
            .await?;
        } else {
            let input = McpGatewaySignInCompleteInput {
                server: name,
                project_id: project_id(project)?,
                callback_url,
            };
            live::command(|client| {
                client.call::<methods::McpGatewaySignInComplete>(server.clone(), &input)
            })
            .await?;
        }
        // The dialog closes now; the rows follow when the servers were looked at.
        live::keep_running(async move { ask_again(&server).await });
        Ok(())
    }

    /// Ends the sign-in that Vanish holds for a server.
    pub async fn sign_out(
        server: String,
        project: Option<String>,
        name: String,
    ) -> Result<(), String> {
        let server = ServerKey::new(server);
        let input = McpGatewaySignOutInput {
            server: name,
            project_id: project_id(project)?,
            removing_from: None,
        };
        sign_out(&server, input).await?;
        // Until then the row would offer to sign out again.
        ask_again(&server).await;
        Ok(())
    }

    /// Takes back approvals of tools, by their keys.
    pub async fn revoke(server: String, approvals: Vec<String>) -> Result<(), String> {
        let server = ServerKey::new(server);
        let patch = mcp::revoke(&config(&server)?.settings, &approvals);
        area::save(server, patch).await
    }
}
