//! The user's own MCP servers that want a sign-in. Vanish can sign in itself (`oauth`), once for
//! all chats: their programs then reach the server through `relay`, which adds the token.

mod agents;
mod favicon;
mod http;
pub mod methods;
mod notice;
mod oauth;
pub(crate) mod relay;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast;
use vanish_contracts::{
    McpHttpTransport, McpServerTransport, McpServerVariable, OrchestrationV2AppThread,
    ServerSettings, ThreadId, lit,
};
use vanish_core::sessions::mcp::{McpServer, McpSession, Reach};
use vanish_core::store::reads;
use vanish_http::secrets::SecretStore;

use crate::Mcp;
use crate::user_tools::UserTools;
use favicon::Favicons;
use http::Client;
use methods::Owner;
use oauth::SignIns;
pub(crate) use oauth::Upstream;

pub(crate) struct Gateway {
    client: Arc<Client>,
    sign_ins: Arc<SignIns>,
    favicons: Favicons,
    /// The names of servers the user signs out of. Their open streams end.
    sign_outs: broadcast::Sender<String>,
    /// Who does the sign-in a chat's card asked for, by chat, provider thread and server.
    owners: Mutex<HashMap<(String, String, String), Owner>>,
}

impl Gateway {
    pub(crate) fn new(secrets: SecretStore) -> Self {
        let client = Arc::<Client>::default();
        Self {
            sign_ins: Arc::new(SignIns::new(secrets, Arc::clone(&client))),
            client,
            favicons: Favicons::default(),
            sign_outs: broadcast::channel(16).0,
            owners: Mutex::default(),
        }
    }

    /// Whether a chat reaches the server through Vanish.
    fn passes_on(&self, settings: &ServerSettings, server: &McpServer) -> bool {
        settings.mcp_gateway_enabled
            && Upstream::of(&server.name, &server.transport)
                .is_some_and(|server| self.sign_ins.holds(&server))
    }

    /// Leads a chat's program to Vanish instead of the servers Vanish is signed in to, and keeps
    /// the client secrets of all servers from it.
    pub(crate) fn lead(&self, settings: &ServerSettings, session: &mut McpSession) {
        if !settings.mcp_gateway_enabled {
            return;
        }
        let own = match &session.reach {
            Reach::Http(address) => Some(address.clone()),
            Reach::Bridge { .. } => None,
        };
        let variable = |name: &str, value: &str| McpServerVariable {
            name: name.to_owned(),
            value: value.to_owned(),
            sensitive: true,
            value_redacted: None,
            stored_as: None,
        };
        for server in &mut session.servers {
            if let Some(own) = &own
                && self.passes_on(settings, server)
            {
                let mut headers = vec![variable("Authorization", session.authorization.expose())];
                headers.extend(
                    session
                        .headers
                        .iter()
                        .map(|(name, value)| variable(name, value)),
                );
                server.transport = McpServerTransport::Http(McpHttpTransport {
                    r#type: lit::Http,
                    url: format!("{own}/up/{}", server.name),
                    headers,
                    oauth: None,
                });
            } else if let McpServerTransport::Http(http) = &mut server.transport
                && let Some(oauth) = &mut http.oauth
            {
                oauth.client_secret = None;
            }
        }
    }
}

impl Mcp {
    pub(crate) async fn live_thread(&self, id: &ThreadId) -> Option<OrchestrationV2AppThread> {
        let (store, id) = (&self.threads.env().store, id.clone());
        let thread = store.read(move |conn| reads::thread(conn, &id)).await;
        thread
            .inspect_err(|error| tracing::warn!(%error, "a chat's tools could not be read"))
            .ok()?
            .filter(|thread| thread.deleted_at.is_none())
    }

    /// What the settings, the project and the chat give its programs, the variables filled in.
    pub(crate) fn user_tools(
        &self,
        settings: &ServerSettings,
        thread: &OrchestrationV2AppThread,
    ) -> UserTools {
        let mut tools = UserTools::of(
            settings,
            Some(&thread.project_id),
            thread.tool_overrides.as_ref(),
        );
        let missing = tools.fill_in(|name| self.host.variable(name));
        if !missing.is_empty() {
            tracing::warn!(
                thread_id = %thread.id,
                ?missing,
                "MCP servers whose environment variables are not set are left out"
            );
        }
        tools
    }
}
