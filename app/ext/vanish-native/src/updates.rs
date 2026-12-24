//! Where new versions of Vanish come from. nsh's updater checks, downloads and replaces the app;
//! the bytes it asks for come from a connected computer, whose `gh` reads the owner's releases. So
//! no app holds a token, and a phone needs nothing but its connection.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use nsh_core::prelude::*;
use nsh_core::runtime::{UpdaterSink, set_updater_transport};
use vanish_client::{Client, FeedEvent, Phase, ServerKey};

use crate::live;

/// What nsh.json names as the source of updates.
const RELEASES: &str = "https://github.com/RusticStack/Vanish/releases/";

/// The computers to ask, in this order. The updater asks on a thread of its own.
static COMPUTERS: Mutex<Option<(Weak<Client>, Vec<ServerKey>)>> = Mutex::new(None);

/// The path on a server for a file of a release.
fn path(url: &str) -> Option<String> {
    let rest = url.strip_prefix(RELEASES)?;
    let (tag, name) = match rest.strip_prefix("latest/download/") {
        Some(name) => ("latest", name),
        None => rest.strip_prefix("download/")?.split_once('/')?,
    };
    Some(format!("/api/update/{tag}/{name}"))
}

fn fetch(url: &str, from: u64, sink: UpdaterSink<'_>) -> Result<(), String> {
    let path = path(url).ok_or("This is not a file of a Vanish release.")?;
    let computers = COMPUTERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|error| error.to_string())?;
    let mut refused = None;
    for (client, server) in computers
        .iter()
        .flat_map(|(client, servers)| servers.iter().map(move |server| (client, server)))
    {
        let Some(client) = client.upgrade() else {
            break;
        };
        let mut feed = client.read_path(server.clone(), path.clone(), from);
        // The app may quit meanwhile, and then it alone ends the client.
        drop(client);
        let mut whole = None;
        loop {
            match runtime.block_on(feed.next()) {
                Some(FeedEvent::Value(piece)) => {
                    sink(piece.at, &piece.bytes, piece.total)?;
                    let end = piece.at + piece.bytes.len() as u64;
                    whole = Some(piece.total.is_none_or(|total| total == end));
                }
                Some(FeedEvent::Failed(error)) if whole.is_some() => return Err(error.to_string()),
                Some(FeedEvent::Failed(error)) => {
                    // The first computer is the one that is meant to answer.
                    refused.get_or_insert(error.to_string());
                    break;
                }
                Some(FeedEvent::Restarted) => {}
                None if whole == Some(true) => return Ok(()),
                None => return Err("The connection dropped before this finished.".to_owned()),
            }
        }
    }
    Err(refused.unwrap_or_else(|| "No computer with Vanish is connected.".to_owned()))
}

/// Where new versions of Vanish come from.
#[module]
pub struct Updates;

#[module]
impl Updates {
    /// Lets `nsh/updater` ask the computers that are connected now, this one first. Call it
    /// before every check. False when none is connected.
    pub fn prepare() -> bool {
        set_updater_transport(fetch);
        let Some(client) = live::client() else {
            return false;
        };
        let mut servers = client.servers();
        servers.retain(|server| server.connection.phase == Phase::Connected);
        servers.sort_by_key(|server| !server.this_machine);
        let keys: Vec<ServerKey> = servers.iter().map(|server| server.key.clone()).collect();
        let any = !keys.is_empty();
        let mut computers = COMPUTERS.lock().unwrap_or_else(PoisonError::into_inner);
        *computers = Some((Arc::downgrade(&client), keys));
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_releases_are_asked_for() {
        let at = |rest: &str| path(&format!("{RELEASES}{rest}"));
        assert_eq!(
            at("latest/download/latest.json").as_deref(),
            Some("/api/update/latest/latest.json")
        );
        assert_eq!(
            at("download/v1.2.0/Vanish-1.2.0-windows-x86_64.zip").as_deref(),
            Some("/api/update/v1.2.0/Vanish-1.2.0-windows-x86_64.zip")
        );
        assert_eq!(at("tag/v1.2.0"), None);
        assert_eq!(path("https://example.com/latest.json"), None);
    }
}
