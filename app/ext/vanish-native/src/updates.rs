//! Where new versions of Vanish come from. nsh's updater checks, downloads and replaces the app;
//! the bytes it asks for come from a connected computer, which reads the public releases. So a phone
//! needs nothing but its connection.
//!
//! Any connected computer may answer, so none of them is believed: the updater takes only what is
//! signed with the key in nsh.json.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use nsh_core::prelude::*;
use nsh_core::runtime::{UpdaterSink, set_updater_transport};
use serde::Deserialize;
use vanish_client::{Client, FeedEvent, Phase, ServerKey};

use crate::live;
use crate::server::is_older;

/// What nsh.json names as the source of updates.
const RELEASES: &str = "https://github.com/RusticStack/Vanish/releases/";
/// What the newest release says about itself.
const MANIFEST: &str = "/api/update/latest/latest.json";
const DESKTOP: &str = "/api/update/latest/desktop.json";

#[derive(Clone)]
struct Asking {
    client: Weak<Client>,
    /// In this order.
    computers: Vec<ServerKey>,
    app: Release,
}

/// An app and one version of it.
#[derive(Clone, Deserialize)]
struct Release {
    id: String,
    version: String,
}

/// The updater asks on a thread of its own.
static ASKING: Mutex<Option<Asking>> = Mutex::new(None);

/// The path on a server for a file of a release.
fn path(url: &str, compact: bool) -> Option<String> {
    let rest = url.strip_prefix(RELEASES)?;
    let (tag, name) = match rest.strip_prefix("latest/download/") {
        Some(name) => ("latest", name),
        None => rest.strip_prefix("download/")?.split_once('/')?,
    };
    // The installed variant chooses both halves. NSH checks the signature over the original
    // bytes, and the archive itself comes from the signed, versioned URL as usual.
    let name = match (compact, tag, name) {
        (true, "latest", "latest.json") => "desktop.json",
        (true, "latest", "latest.json.sig") => "desktop.json.sig",
        _ => name,
    };
    Some(format!("/api/update/{tag}/{name}"))
}

/// The updater checks the signature, but not whose release it is, and it is silent about an old one.
fn check(manifest: &[u8], app: &Release) -> Result<(), String> {
    let found: Release = serde_json::from_slice(manifest)
        .map_err(|_| "The newest release of Vanish does not say what is in it.")?;
    if found.id != app.id {
        return Err("The newest release is of another app, so it is not installed.".to_owned());
    }
    if is_older(&found.version, &app.version) {
        return Err(format!(
            "The newest release is version {}, which is older than this one, so it is not installed.",
            found.version
        ));
    }
    Ok(())
}

fn fetch(url: &str, from: u64, sink: UpdaterSink<'_>) -> Result<(), String> {
    let compact =
        cfg!(any(windows, target_os = "linux")) && crate::machines::deployment_index().is_some();
    let path = path(url, compact).ok_or("This is not a file of a Vanish release.")?;
    let asking = ASKING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .ok_or("No computer with Vanish is connected.")?;
    if path != MANIFEST && path != DESKTOP {
        return ask(&asking, &path, from, sink);
    }
    let mut manifest = Vec::new();
    ask(&asking, &path, 0, &mut |_, bytes, _| {
        // The updater refuses a larger one.
        if manifest.len() + bytes.len() > 1 << 20 {
            return Err("The newest release of Vanish does not say what is in it.".to_owned());
        }
        manifest.extend_from_slice(bytes);
        Ok(())
    })?;
    check(&manifest, &asking.app)?;
    sink(0, &manifest, Some(manifest.len() as u64))
}

/// The bytes of a file from the first computer that has it.
fn ask(asking: &Asking, path: &str, from: u64, sink: UpdaterSink<'_>) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|error| error.to_string())?;
    let mut refused = None;
    for server in &asking.computers {
        let Some(client) = asking.client.upgrade() else {
            break;
        };
        let mut feed = client.read_path(server.clone(), path.to_owned(), from);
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
    /// Lets `nsh/updater` ask the computers that are connected now, this one first, about newer
    /// versions of this app. Call it before every check. False when none is connected.
    pub fn prepare(id: String, version: String) -> bool {
        set_updater_transport(fetch);
        let Some(client) = live::client() else {
            return false;
        };
        let mut servers = client.servers();
        servers.retain(|server| server.connection.phase == Phase::Connected);
        servers.sort_by_key(|server| !server.this_machine);
        let computers: Vec<ServerKey> = servers.iter().map(|server| server.key.clone()).collect();
        let any = !computers.is_empty();
        *ASKING.lock().unwrap_or_else(PoisonError::into_inner) = Some(Asking {
            client: Arc::downgrade(&client),
            computers,
            app: Release { id, version },
        });
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_releases_are_asked_for() {
        let at = |rest: &str| path(&format!("{RELEASES}{rest}"), false);
        assert_eq!(
            at("latest/download/latest.json").as_deref(),
            Some("/api/update/latest/latest.json")
        );
        assert_eq!(
            at("download/v1.2.0/Vanish-1.2.0-windows-x86_64.zip").as_deref(),
            Some("/api/update/v1.2.0/Vanish-1.2.0-windows-x86_64.zip")
        );
        assert_eq!(at("tag/v1.2.0"), None);
        assert_eq!(path("https://example.com/latest.json", false), None);
    }

    #[test]
    fn compact_updates_take_the_matching_signature_and_keep_versioned_paths() {
        let at = |rest: &str| path(&format!("{RELEASES}{rest}"), true);
        assert_eq!(at("latest/download/latest.json").as_deref(), Some(DESKTOP));
        assert_eq!(
            at("latest/download/latest.json.sig").as_deref(),
            Some("/api/update/latest/desktop.json.sig")
        );
        assert_eq!(
            at("download/vanish-1.2.3/VanishDesktop-1.2.3-linux-x86_64.tar.gz").as_deref(),
            Some("/api/update/vanish-1.2.3/VanishDesktop-1.2.3-linux-x86_64.tar.gz")
        );
    }

    #[test]
    fn only_newer_versions_of_this_app_are_taken() {
        let app = Release {
            id: "dev.rusticstack.vanish".to_owned(),
            version: "1.10.0".to_owned(),
        };
        let told = |id: &str, version: &str| {
            let manifest = serde_json::json!({ "id": id, "version": version, "platforms": {} });
            check(manifest.to_string().as_bytes(), &app)
        };
        assert_eq!(told(&app.id, "1.11.0"), Ok(()));
        assert_eq!(told(&app.id, "1.10.0"), Ok(()));
        assert!(told(&app.id, "1.9.0").is_err());
        assert!(told("dev.example.other", "2.0.0").is_err());
        assert!(check(b"{}", &app).is_err());
    }
}
