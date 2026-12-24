//! What the panel and the settings ask about the browser besides its tabs.

use nsh_core::prelude::*;
use vanish_client::contracts::{
    BrowserProfile, BrowserProfileKind, BrowserSearchEngine, PreviewClearProfileInput,
    PreviewReportProfilesInput, SubscribeDiscoveredLocalServersInput, methods,
};
use vanish_client::preview::viewport::{self, Category};
use vanish_client::preview::{self, address};
use vanish_client::{Client, FeedEvent, SaveStep, ServerKey};

use super::sample;
use crate::live::{self, LiveFeed};

/// A kind of device.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum BrowserDeviceKind {
    Phone,
    Tablet,
}

/// A device whose size a page can have.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserDevice {
    pub id: String,
    pub name: String,
    pub kind: BrowserDeviceKind,
    /// The visible part of a page held upright, in its own pixels.
    pub width: u32,
    pub height: u32,
}

/// Where words of the address bar are looked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, PropEnum)]
pub enum BrowserSearch {
    #[default]
    Duckduckgo,
    Google,
    Bing,
    Brave,
    Kagi,
    Ecosia,
    /// At an address of the user's own.
    Custom,
}

impl From<BrowserSearch> for BrowserSearchEngine {
    fn from(search: BrowserSearch) -> Self {
        match search {
            BrowserSearch::Duckduckgo => Self::Duckduckgo,
            BrowserSearch::Google => Self::Google,
            BrowserSearch::Bing => Self::Bing,
            BrowserSearch::Brave => Self::Brave,
            BrowserSearch::Kagi => Self::Kagi,
            BrowserSearch::Ecosia => Self::Ecosia,
            BrowserSearch::Custom => Self::Custom,
        }
    }
}

/// A page the user opened.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserVisit {
    /// Without a name and a password.
    pub url: String,
    /// Two addresses of one place have the same.
    pub key: String,
    /// How it is shown.
    pub label: String,
}

/// Logins, cookies and other data of pages, kept apart from those of other profiles.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserProfileRow {
    pub id: String,
    pub name: String,
    /// It forgets everything with its last tab.
    pub incognito: bool,
}

/// A web server that runs on the server's computer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct BrowserServer {
    /// The program that listens; null when it is not known.
    pub program: Option<String>,
    /// Its host and port.
    pub place: String,
    /// What to open.
    pub url: String,
}

/// The browser of the servers: addresses, devices, profiles and files.
#[module]
pub struct Browser;

#[module]
impl Browser {
    /// The devices whose sizes are offered, in their order.
    pub fn devices() -> Vec<BrowserDevice> {
        let side = |side: u64| u32::try_from(side).unwrap_or(u32::MAX);
        viewport::PRESETS
            .iter()
            .map(|preset| BrowserDevice {
                id: preset.id.to_string(),
                name: preset.label.to_owned(),
                kind: match preset.category {
                    Category::Phone => BrowserDeviceKind::Phone,
                    Category::Tablet => BrowserDeviceKind::Tablet,
                },
                width: side(preset.width),
                height: side(preset.height),
            })
            .collect()
    }

    /// The steps of the zoom, smallest first.
    pub fn zoom_steps() -> Vec<f64> {
        viewport::ZOOM_FACTORS.to_vec()
    }

    /// The page or the search a text of the address bar means. Fails for what is no web address.
    pub fn address(text: String, search: BrowserSearch, custom: String) -> Result<String, String> {
        address::resolve(&text, &address::search_template(search.into(), &custom))
            .map_err(|_| "Enter an http or https URL.".to_owned())
    }

    /// Whether words can be looked for at this address: a web address with `%s` in its path or
    /// its query.
    pub fn can_search(template: String) -> bool {
        address::is_search_template(&template)
    }

    /// The place an address stands for; null when it is no web page.
    pub fn visit(address: String) -> Option<BrowserVisit> {
        preview::visit(&address).map(|visit| BrowserVisit {
            url: visit.url,
            key: visit.key,
            label: visit.label,
        })
    }

    /// Whether an address names the server's own computer, and that is not this one: only the
    /// server's browser gets there.
    pub fn is_only_there(server: String, url: String) -> bool {
        let Some(client) = live::client() else {
            return sample::is_only_there(&url);
        };
        client
            .server(&ServerKey::new(server))
            .is_some_and(|server| !server.this_machine)
            && address::stays_on_computer(&url)
    }

    /// Tells a server the profiles of this app, which agents can name, and how many pictures a
    /// second a recording has.
    pub async fn report_profiles(
        server: String,
        profiles: Vec<BrowserProfileRow>,
        first: String,
        frame_rate: u32,
    ) -> Result<(), String> {
        let profiles = profiles.into_iter().map(|profile| BrowserProfile {
            id: profile.id,
            name: profile.name,
            kind: if profile.incognito {
                BrowserProfileKind::Incognito
            } else {
                BrowserProfileKind::Persistent
            },
        });
        let input = PreviewReportProfilesInput {
            profiles: profiles.collect(),
            default_profile_id: first,
            recording_frame_rate: Some(u64::from(frame_rate)),
        };
        command::<methods::PreviewReportProfiles>(server, &input).await
    }

    /// Forgets the logins and all other data of a profile.
    pub async fn clear_profile(server: String, profile: String) -> Result<(), String> {
        let input = PreviewClearProfileInput {
            profile_id: profile,
        };
        command::<methods::PreviewClearProfile>(server, &input).await
    }

    /// Saves a file a page downloaded, at a path the user chose.
    pub async fn save_file(
        server: String,
        thread: String,
        tab: String,
        file: String,
        target: String,
    ) -> Result<(), String> {
        let Some(client) = live::client() else {
            return Ok(());
        };
        let server = ServerKey::new(server);
        let thread = thread.as_str().into();
        let mut steps = client.save_browser_download(server, &thread, &tab, &file, target.into());
        while let Some(step) = steps.next().await {
            match step {
                FeedEvent::Value(SaveStep::Saved) => return Ok(()),
                FeedEvent::Failed(error) => return Err(error.to_string()),
                _ => {}
            }
        }
        Err("The connection to the server was lost.".to_owned())
    }

    /// Gives a page the files it asked for; none tells it that the user chose nothing.
    pub async fn give_files(
        server: String,
        thread: String,
        tab: String,
        chooser: String,
        files: Vec<String>,
    ) -> Result<(), String> {
        if live::client().is_none() {
            sample::chosen(&tab);
            return Ok(());
        }
        let thread = thread.as_str().into();
        let files = files.into_iter().map(Into::into).collect();
        let server = ServerKey::new(server);
        live::command(|client| client.answer_file_chooser(server, &thread, &tab, &chooser, files))
            .await
    }
}

async fn command<M>(server: String, input: &M::Input) -> Result<(), String>
where
    M: vanish_client::contracts::Rpc<Output = ()> + 'static,
{
    if live::client().is_none() {
        return Ok(());
    }
    live::command(|client| client.call::<M>(ServerKey::new(server), input)).await
}

/// The web servers that run on a server's computer, those of the project's scripts first.
#[class]
pub struct BrowserServers(LiveFeed<Vec<BrowserServer>>);

#[class]
impl BrowserServers {
    /// The scan runs for as long as this lives.
    pub fn new(server: String, project: Option<String>) -> Self {
        let key = ServerKey::new(server);
        let configured = live::client()
            .and_then(|client| addresses(&client, &key, project.as_deref()?))
            .unwrap_or_default();
        let input = SubscribeDiscoveredLocalServersInput {
            configured_urls: (!configured.is_empty()).then(|| configured.clone()),
        };
        Self(LiveFeed::new::<methods::SubscribeDiscoveredLocalServers>(
            key,
            &input,
            move |servers: &mut Vec<BrowserServer>, event| match event {
                FeedEvent::Value(scan) => {
                    let found = preview::local_servers(&scan, &configured);
                    *servers = found.into_iter().map(row).collect();
                }
                // Without a scan nothing is offered; an address can still be typed.
                FeedEvent::Restarted | FeedEvent::Failed(_) => servers.clear(),
            },
        ))
    }

    /// Those that run now.
    pub fn now(&self) -> Vec<BrowserServer> {
        if live::client().is_none() {
            return sample::servers();
        }
        self.0.now()
    }

    /// Hears which run after each change.
    pub fn on_change(&self, #[args(servers)] listener: Callback<Vec<BrowserServer>>) -> Stop {
        self.0.on_change(listener)
    }
}

fn row(server: preview::LocalServer) -> BrowserServer {
    BrowserServer {
        program: server.program,
        place: format!("{}:{}", server.host, server.port),
        url: server.url,
    }
}

/// The addresses the scripts of a project name.
fn addresses(client: &Client, server: &ServerKey, project: &str) -> Option<Vec<String>> {
    let server = client.server(server)?;
    let project = server.chats.projects.get(project)?;
    let named = project
        .scripts
        .iter()
        .filter_map(|script| script.preview_url.clone());
    Some(named.collect())
}
