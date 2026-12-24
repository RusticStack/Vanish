//! The servers that run on the computer of a chat because of it, such as a dev server.

use nsh_core::prelude::*;
use vanish_client::contracts::{
    DiscoveredLocalServer, PreviewStopLocalServerInput, SubscribeDiscoveredLocalServersInput,
    methods,
};
use vanish_client::{FeedEvent, ServerKey};

use crate::live::{self, LiveFeed};

/// A server that a terminal or the agent of the chat started.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DevServer {
    /// The same for as long as it runs.
    pub key: String,
    /// Where it listens.
    pub port: u32,
    /// Its address on that computer.
    pub url: String,
    /// The program behind it.
    pub process: Option<String>,
    /// The agent started it; otherwise it runs in a terminal.
    pub by_agent: bool,
    /// The process to stop; null when it cannot be stopped from here.
    pub pid: Option<f64>,
}

#[allow(clippy::cast_precision_loss)]
fn shown(found: &DiscoveredLocalServer, stops: bool) -> DevServer {
    DevServer {
        key: format!("{}:{}", found.pid.unwrap_or_default(), found.port),
        port: u32::try_from(found.port).unwrap_or_default(),
        url: found.url.clone(),
        process: found.process_name.clone(),
        by_agent: found.terminal.is_none(),
        pid: found.pid.filter(|_| stops).map(|pid| pid as f64),
    }
}

fn can_stop(server: &ServerKey) -> bool {
    live::client()
        .and_then(|client| client.server(server))
        .and_then(|server| server.config.clone())
        .is_some_and(|config| config.environment.capabilities.local_server_stop == Some(true))
}

fn started_by(found: &DiscoveredLocalServer, thread: &str) -> bool {
    let terminal = found.terminal.as_ref().map(|terminal| &terminal.thread_id);
    let agent = found.agent.iter().flatten().map(|agent| &agent.thread_id);
    terminal
        .into_iter()
        .chain(agent)
        .any(|starter| starter.as_str() == thread)
}

/// The servers of one chat. The computer is only searched while somebody follows.
#[class]
pub struct DevServers(LiveFeed<Vec<DevServer>>);

#[class]
impl DevServers {
    /// Follows a chat.
    pub fn new(server: String, thread: String) -> Self {
        let key = ServerKey::new(server);
        Self(LiveFeed::new::<methods::SubscribeDiscoveredLocalServers>(
            key.clone(),
            &SubscribeDiscoveredLocalServersInput {
                configured_urls: None,
            },
            move |state: &mut Vec<DevServer>, event| match event {
                FeedEvent::Value(list) => {
                    let stops = can_stop(&key);
                    *state = list
                        .servers
                        .iter()
                        .filter(|found| started_by(found, &thread))
                        .map(|found| shown(found, stops))
                        .collect();
                }
                // What ran stays until the server speaks again.
                FeedEvent::Restarted => {}
                FeedEvent::Failed(_) => state.clear(),
            },
        ))
    }

    /// The servers.
    pub fn now(&self) -> Vec<DevServer> {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(servers)] listener: Callback<Vec<DevServer>>) -> Stop {
        self.0.on_change(listener)
    }

    /// Opens the port of one that runs on another computer here, and gives the address by which a
    /// browser of this computer finds it. It stays open until [`Self::close_here`], or until the
    /// app ends.
    pub async fn open_here(server: String, url: String) -> Result<String, String> {
        let (scheme, rest) = url
            .split_once("://")
            .ok_or("This is no address of a server.")?;
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        let usual = if scheme.eq_ignore_ascii_case("https") {
            443
        } else {
            80
        };
        let port = authority
            .rsplit_once(':')
            .and_then(|(_, port)| port.parse().ok());
        let port = port.unwrap_or(usual);
        let opened = live::command(|client| client.open_port(ServerKey::new(server), port)).await?;
        Ok(format!("{scheme}://localhost:{}{path}", opened.local_port))
    }

    /// Closes the port that [`Self::open_here`] opened.
    pub fn close_here(server: String, port: u32) {
        if let (Some(client), Ok(port)) = (live::client(), u16::try_from(port)) {
            client.close_port(ServerKey::new(server), port);
        }
    }

    /// Stops one of them, with everything it started.
    pub async fn stop(server: String, pid: f64, port: u32) -> Result<(), String> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let input = PreviewStopLocalServerInput {
            pid: pid as u64,
            port: port.into(),
        };
        live::command(|client| {
            client.call::<methods::PreviewStopLocalServer>(ServerKey::new(server), &input)
        })
        .await
    }
}
