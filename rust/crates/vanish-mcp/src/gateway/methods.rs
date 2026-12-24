//! What the clients ask about the user's MCP servers and their sign-ins (`mcpGateway.*` and
//! `provider.mcpSignIn.*`). Texts for people name the server and never repeat what it answered.

use std::collections::HashSet;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::stream;
use indexmap::IndexMap;
use serde_json::json;
use vanish_contracts::{
    DateTimeUtc, McpGatewayServer, McpGatewayServerInput, McpGatewayServerSignIn as Shown,
    McpGatewayServers, McpGatewayServersInput, McpGatewaySignInCompleteInput,
    McpGatewaySignInStartResult, McpGatewaySignOutInput, McpGatewayUnavailableReason as Reason,
    McpServerIcons, McpServerTransport, ProjectId, ProviderMcpSignInCompleteInput,
    ProviderMcpSignInCompleteResult, ProviderMcpSignInError, ProviderMcpSignInStartInput,
    ProviderMcpSignInStartResult, ProviderSessionId, ProviderThreadId, ServerSettings,
    ServerSettingsError, ServerSettingsPatch, ThreadId, lit,
};
use vanish_core::model::{Error, ProviderError, ProviderErrorKind, ProviderSession};
use vanish_core::sessions::mcp::McpServer;
use vanish_core::store::reads;

use super::Upstream;
use super::oauth::{SignInError, Status};
use crate::Mcp;
use crate::failures::News;
use crate::user_tools::{UserTools, summary};

/// How long a server may take to say whether it has a sign-in.
const STATUS_WAIT: Duration = Duration::from_secs(10);
pub(super) const AT_ONCE: usize = 4;

/// Who does a sign-in. Its end goes to the one who started it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Owner {
    Vanish,
    Agent,
}

type Failure = ProviderMcpSignInError;

fn fail(server: &str, detail: impl Into<String>) -> Failure {
    Failure {
        tag: lit::ProviderMcpSignInError,
        server: server.to_owned(),
        detail: detail.into(),
    }
}

fn refused(server: &str) -> impl Fn(SignInError) -> Failure {
    move |error| fail(server, error.detail)
}

fn over(server: &str) -> Failure {
    fail(
        server,
        "The agent session has ended. Send a message, then sign in again.",
    )
}

/// A server of the settings.
struct Configured {
    name: String,
    /// As the settings have it. The filled-in one can hold a secret.
    summary: String,
    /// With the values of environment variables. As in the settings when one is not set.
    transport: McpServerTransport,
    on: bool,
}

impl Configured {
    fn upstream(&self) -> Option<Upstream> {
        Upstream::of(&self.name, &self.transport)
    }

    /// Why Vanish cannot sign in to it.
    fn unavailable(&self, enabled: bool) -> Option<Reason> {
        if matches!(self.transport, McpServerTransport::Stdio(_)) {
            Some(Reason::RunsLocally)
        } else if !self.on {
            Some(Reason::TurnedOff)
        } else if self.upstream().is_none() {
            Some(Reason::InsecureAddress)
        } else {
            (!enabled).then_some(Reason::LabsOff)
        }
    }
}

/// The servers of the environment itself, or those a project has of its own.
fn own_servers<'a>(
    settings: &'a ServerSettings,
    project: Option<&ProjectId>,
) -> Vec<(&'a str, &'a McpServerTransport)> {
    let mut servers: Vec<_> = match project {
        None => settings
            .mcp_servers
            .iter()
            .map(|(name, server)| (name.as_str(), &server.transport))
            .collect(),
        Some(project) => settings
            .project_settings_overrides
            .get(project)
            .and_then(|own| own.mcp_servers.as_ref())
            .into_iter()
            .flatten()
            // Without a transport it is only a switch for the environment's server.
            .filter_map(|(name, server)| Some((name.as_str(), server.transport.as_ref()?)))
            .collect(),
    };
    servers.sort_unstable_by_key(|(name, _)| *name);
    servers
}

impl Mcp {
    fn filled_in(&self, name: &str, transport: &McpServerTransport) -> McpServerTransport {
        let mut one = UserTools {
            servers: vec![McpServer {
                name: name.to_owned(),
                transport: transport.clone(),
            }],
            ..UserTools::default()
        };
        one.fill_in(|name| self.host.variable(name));
        one.servers
            .pop()
            .map_or_else(|| transport.clone(), |server| server.transport)
    }

    fn configured(
        &self,
        settings: &ServerSettings,
        project: Option<&ProjectId>,
    ) -> Vec<Configured> {
        let on: HashSet<String> = UserTools::of(settings, project, None)
            .servers
            .into_iter()
            .map(|server| server.name)
            .collect();
        own_servers(settings, project)
            .into_iter()
            .map(|(name, transport)| Configured {
                name: name.to_owned(),
                summary: summary(transport),
                transport: self.filled_in(name, transport),
                on: on.contains(name),
            })
            .collect()
    }

    /// The icon of a server. Nothing is asked of an address Vanish would not sign in at.
    async fn icon_of(&self, server: &Configured) -> Option<String> {
        let upstream = server.upstream()?;
        let gateway = &self.gateway;
        gateway
            .favicons
            .of(&gateway.client, &upstream.http.url)
            .await
    }

    async fn shown(&self, server: &Configured, enabled: bool) -> McpGatewayServer {
        let unavailable = server.unavailable(enabled);
        let sign_ins = &self.gateway.sign_ins;
        let status = async {
            let Some(upstream) = server.upstream() else {
                return Status::NoSignIn;
            };
            // Signed in stays signed in while the server is away, and must be possible to end.
            if sign_ins.holds(&upstream) {
                return Status::SignedIn;
            }
            tokio::time::timeout(STATUS_WAIT, sign_ins.status(&upstream))
                .await
                .unwrap_or(Status::Unreachable)
        };
        let (status, icon) = tokio::join!(status, self.icon_of(server));
        McpGatewayServer {
            name: server.name.clone(),
            summary: server.summary.clone(),
            unavailable,
            icon,
            sign_in: match status {
                Status::SignedIn => Shown::SignedIn,
                Status::SignedOut => Shown::SignedOut,
                Status::NoSignIn => Shown::NoSignIn,
                Status::Unreachable | Status::UntrustedCertificate => Shown::Unreachable,
            },
            unreachable_reason: (status == Status::UntrustedCertificate)
                .then_some(lit::UntrustedCertificate),
        }
    }

    /// The environment's servers, or one project's own, with their sign-ins and no secrets.
    ///
    /// # Errors
    /// When the settings cannot be read.
    pub async fn gateway_servers(
        &self,
        input: McpGatewayServersInput,
    ) -> Result<McpGatewayServers, Box<ServerSettingsError>> {
        let settings = self.settings.get()?;
        let enabled = settings.mcp_gateway_enabled;
        let servers = self.configured(&settings, input.project_id.as_ref());
        // A borrowed item would keep the server from sending this future to another thread.
        let servers = stream::iter(servers)
            .map(|server| async move { self.shown(&server, enabled).await })
            .buffered(AT_ONCE)
            .collect()
            .await;
        Ok(McpGatewayServers {
            enabled,
            servers,
            project_id: input.project_id,
        })
    }

    /// The icons alone, without asking the servers for their sign-ins.
    ///
    /// # Errors
    /// When the settings cannot be read.
    pub async fn server_icons(&self) -> Result<McpServerIcons, Box<ServerSettingsError>> {
        let settings = self.settings.get()?;
        let servers = self.configured(&settings, None);
        let icons: Vec<_> = stream::iter(servers)
            .map(|server| async move {
                let icon = self.icon_of(&server).await?;
                Some((server.name, icon))
            })
            .buffered(AT_ONCE)
            .collect()
            .await;
        Ok(McpServerIcons {
            icons: icons.into_iter().flatten().collect::<IndexMap<_, _>>(),
        })
    }

    fn settings_for(&self, server: &str) -> Result<Arc<ServerSettings>, Failure> {
        self.settings.get().map_err(|error| {
            tracing::warn!(%error, "the MCP servers could not be read");
            fail(server, "Couldn't read this environment's settings.")
        })
    }

    /// A server Vanish may sign in to now.
    fn signable(&self, name: &str, project: Option<&ProjectId>) -> Result<Upstream, Failure> {
        let settings = self.settings_for(name)?;
        let servers = self.configured(&settings, project);
        let Some(server) = servers.into_iter().find(|server| server.name == name) else {
            let place = if project.is_none() {
                "environment"
            } else {
                "project"
            };
            return Err(fail(
                name,
                format!("{name} isn't one of this {place}'s servers."),
            ));
        };
        let cannot = || {
            fail(
                name,
                format!("Vanish can't sign {name} in for the gateway."),
            )
        };
        match server.unavailable(settings.mcp_gateway_enabled) {
            None => server.upstream().ok_or_else(cannot),
            Some(Reason::LabsOff) => Err(fail(
                name,
                "Turn on Labs → MCP gateway to sign servers in here.",
            )),
            Some(_) => Err(cannot()),
        }
    }

    /// Starts Vanish's own sign-in to a server, outside any chat.
    ///
    /// # Errors
    /// What the user is told.
    pub async fn gateway_sign_in_start(
        &self,
        input: McpGatewayServerInput,
    ) -> Result<McpGatewaySignInStartResult, Failure> {
        let server = self.signable(&input.server, input.project_id.as_ref())?;
        let started = self.gateway.sign_ins.start(&server).await;
        Ok(McpGatewaySignInStartResult {
            authorization_url: started.map_err(refused(&input.server))?,
        })
    }

    /// Ends it with the address the browser came to.
    ///
    /// # Errors
    /// What the user is told.
    pub async fn gateway_sign_in_complete(
        &self,
        input: McpGatewaySignInCompleteInput,
    ) -> Result<ProviderMcpSignInCompleteResult, Failure> {
        let name = &input.server;
        let server = self.signable(name, input.project_id.as_ref())?;
        let sign_ins = &self.gateway.sign_ins;
        let completed = sign_ins.complete(&server, &input.callback_url).await;
        completed.map_err(refused(name))?;
        self.signed_in(name).await;
        for (session_id, thread_id) in self.sessions.open_sessions() {
            self.take_up(&session_id, &thread_id, name).await;
        }
        Ok(self.signed_in_now())
    }

    /// Forgets a sign-in, also with the gateway off: every sign-in needs a way out. With
    /// `removing_from` the server is about to go from there, and a sign-in another place uses stays.
    ///
    /// # Errors
    /// What the user is told.
    pub async fn gateway_sign_out(&self, input: McpGatewaySignOutInput) -> Result<(), Failure> {
        let name = &input.server;
        let settings = self.settings_for(name)?;
        let removing = input.removing_from.is_some();
        let project = input.removing_from.unwrap_or(input.project_id);
        let find = |project: Option<&ProjectId>| {
            let servers = own_servers(&settings, project);
            let (_, transport) = servers.into_iter().find(|(own, _)| own == name)?;
            Some(self.filled_in(name, transport))
        };
        let Some(transport) = find(project.as_ref()) else {
            return Err(fail(name, format!("{name} isn't configured here.")));
        };
        let Some(server) = Upstream::of(name, &transport) else {
            return Ok(());
        };
        if removing {
            let projects = settings.project_settings_overrides.keys().map(Some);
            let used = projects
                .chain([None])
                .filter(|place| *place != project.as_ref())
                .filter_map(find)
                .filter_map(|transport| Upstream::of(name, &transport))
                .any(|other| {
                    other.http.url == server.http.url && self.gateway.sign_ins.holds(&other)
                });
            if used {
                return Ok(());
            }
        }
        let signed_out = self.gateway.sign_ins.sign_out(&server).await;
        signed_out.map_err(refused(name))?;
        // Nobody listens while no program is connected.
        let _ = self.gateway.sign_outs.send(name.clone());
        Ok(())
    }

    fn signed_in_now(&self) -> ProviderMcpSignInCompleteResult {
        ProviderMcpSignInCompleteResult {
            signed_in_at: self.now().to_string(),
        }
    }

    fn now(&self) -> DateTimeUtc {
        self.threads.env().clock.now()
    }

    /// The user wants the server: a notice they turned off may come again.
    async fn signed_in(&self, server: &str) {
        self.failures.tell(News::SignedIn(server.to_owned()));
        let Ok(settings) = self.settings.get() else {
            return;
        };
        let dismissed = &settings.dismissed_mcp_sign_ins;
        if !dismissed.iter().any(|name| name == server) {
            return;
        }
        let kept: Vec<_> = dismissed.iter().filter(|name| *name != server).collect();
        let patch =
            serde_json::from_value::<ServerSettingsPatch>(json!({ "dismissedMcpSignIns": kept }));
        let settings = Arc::clone(&self.settings);
        let saved = tokio::task::spawn_blocking(move || {
            let patch = patch.map_err(|error| error.to_string())?;
            let saved = settings.update(&patch);
            saved.map(drop).map_err(|error| error.to_string())
        });
        if let Ok(Err(error)) = saved.await {
            tracing::warn!(error, "the settings could not be saved after a sign-in");
        }
    }

    /// A program keeps the servers it was started with. An idle one ends, and the next message
    /// starts it with the sign-in. A busy one tries the server again: it is there if it already
    /// went through Vanish.
    async fn take_up(&self, session_id: &ProviderSessionId, thread_id: &ThreadId, server: &str) {
        let Some(thread) = self.live_thread(thread_id).await else {
            return;
        };
        let Ok(settings) = self.settings.get() else {
            return;
        };
        let tools = self.user_tools(&settings, &thread);
        let offered = tools
            .servers
            .iter()
            .any(|own| own.name == server && self.gateway.passes_on(&settings, own));
        if !offered {
            return;
        }
        let detail = format!("Signed in to {server}; the next message starts the agent with it.");
        let closed = self
            .sessions
            .close_if_idle(session_id, thread_id, &detail)
            .await;
        if !closed && let Some(session) = self.sessions.get(session_id, thread_id).await {
            let reconnected = session.reconnect_mcp_server(server.to_owned()).await;
            if let Err(error) = reconnected {
                tracing::info!(%thread_id, server, kind = error.kind.tag(), "the sign-in waits for the next session");
            }
        }
    }

    async fn session_of(
        &self,
        thread_id: &ThreadId,
        provider_thread_id: &ProviderThreadId,
    ) -> Result<Option<(ProviderSessionId, Arc<dyn ProviderSession>)>, Error> {
        let (thread, id) = (thread_id.clone(), provider_thread_id.clone());
        let store = &self.threads.env().store;
        let provider_threads = store
            .read(move |conn| reads::provider_threads(conn, &thread))
            .await?;
        let session = provider_threads
            .into_iter()
            .find(|own| own.id == id)
            .and_then(|own| own.provider_session_id);
        let Some(id) = session else {
            return Ok(None);
        };
        let session = self.sessions.get(&id, thread_id).await;
        Ok(session.map(|session| (id, session)))
    }

    async fn agent_session(
        &self,
        input: &ProviderMcpSignInStartInput,
    ) -> Result<Arc<dyn ProviderSession>, Failure> {
        let found = self
            .session_of(&input.thread_id, &input.provider_thread_id)
            .await;
        match found {
            Ok(Some((_, session))) => Ok(session),
            Ok(None) => Err(over(&input.server)),
            Err(error) => {
                tracing::warn!(%error, "a chat's session could not be found");
                Err(over(&input.server))
            }
        }
    }

    /// The chat's server, if Vanish signs in to it rather than the agent.
    async fn own_target(&self, thread_id: &ThreadId, server: &str) -> Option<Upstream> {
        let settings = self.settings.get().ok()?;
        if !settings.mcp_gateway_enabled {
            return None;
        }
        let thread = self.live_thread(thread_id).await?;
        let tools = self.user_tools(&settings, &thread);
        let found = tools.servers.iter().find(|own| own.name == server)?;
        Upstream::of(&found.name, &found.transport)
    }

    fn set_owner(
        &self,
        input: &ProviderMcpSignInStartInput,
        owner: Option<Owner>,
    ) -> Option<Owner> {
        let key = (
            input.thread_id.to_string(),
            input.provider_thread_id.to_string(),
            input.server.clone(),
        );
        let owners = &self.gateway.owners;
        let mut owners = owners.lock().unwrap_or_else(PoisonError::into_inner);
        match owner {
            Some(owner) => owners.insert(key, owner),
            None => owners.remove(&key),
        }
    }

    /// Starts the sign-in a chat's notice asks for: Vanish's own where it can sign in, else that of
    /// the agent's program, which keeps the token itself.
    ///
    /// # Errors
    /// What the user is told.
    pub async fn sign_in_start(
        &self,
        input: ProviderMcpSignInStartInput,
    ) -> Result<ProviderMcpSignInStartResult, Failure> {
        let name = &input.server;
        if let Some(server) = self.own_target(&input.thread_id, name).await {
            match self.gateway.sign_ins.start(&server).await {
                Ok(url) => {
                    self.set_owner(&input, Some(Owner::Vanish));
                    return Ok(ProviderMcpSignInStartResult {
                        authorization_url: Some(url),
                        signed_in_at: None,
                    });
                }
                // The server sends its sign-in somewhere it should not: nobody may go there.
                Err(error) if error.untrusted => return Err(fail(name, error.detail)),
                Err(error) if self.agent_session(&input).await.is_err() => {
                    return Err(fail(name, error.detail));
                }
                Err(_) => {}
            }
        }
        let session = self.agent_session(&input).await?;
        let url = session
            .start_mcp_sign_in(name.clone())
            .await
            .map_err(|error| agent_failure(name, &error, "start"))?;
        self.set_owner(&input, Some(Owner::Agent));
        let signed_in_at = if url.is_none() {
            self.signed_in(name).await;
            Some(self.now().to_string())
        } else {
            None
        };
        Ok(ProviderMcpSignInStartResult {
            authorization_url: url,
            signed_in_at,
        })
    }

    /// Ends it with the address the browser came to.
    ///
    /// # Errors
    /// What the user is told.
    pub async fn sign_in_complete(
        &self,
        input: ProviderMcpSignInCompleteInput,
    ) -> Result<ProviderMcpSignInCompleteResult, Failure> {
        let ProviderMcpSignInCompleteInput {
            thread_id,
            provider_thread_id,
            server,
            callback_url,
        } = input;
        let attempt = ProviderMcpSignInStartInput {
            thread_id,
            provider_thread_id,
            server,
        };
        let name = &attempt.server;
        let again = || fail(name, format!("Start the sign-in to {name} again."));
        // A failed end can be tried again with another address.
        let owner = self.set_owner(&attempt, None).ok_or_else(again)?;
        self.set_owner(&attempt, Some(owner));
        match owner {
            Owner::Vanish => {
                let Some(server) = self.own_target(&attempt.thread_id, name).await else {
                    self.set_owner(&attempt, None);
                    return Err(again());
                };
                let sign_ins = &self.gateway.sign_ins;
                let completed = sign_ins.complete(&server, &callback_url).await;
                completed.map_err(refused(name))?;
            }
            Owner::Agent => {
                let session = self.agent_session(&attempt).await?;
                session
                    .complete_mcp_sign_in(name.clone(), callback_url)
                    .await
                    .map_err(|error| agent_failure(name, &error, "finish"))?;
            }
        }
        self.set_owner(&attempt, None);
        self.signed_in(name).await;
        if owner == Owner::Vanish {
            for (session_id, thread_id) in self.sessions.open_sessions() {
                self.take_up(&session_id, &thread_id, name).await;
            }
        }
        Ok(self.signed_in_now())
    }
}

/// What went wrong in the agent's program can hold addresses and tokens. Only texts written for
/// the user are shown.
fn agent_failure(server: &str, error: &ProviderError, what: &str) -> Failure {
    match error.kind {
        ProviderErrorKind::McpSignIn => fail(server, error.message.clone()),
        ProviderErrorKind::SessionStopped => over(server),
        kind => {
            tracing::warn!(server, kind = kind.tag(), "an agent's sign-in failed");
            fail(server, format!("Couldn't {what} the sign-in to {server}."))
        }
    }
}
