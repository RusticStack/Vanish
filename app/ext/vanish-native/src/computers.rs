//! The computers a phone works with: how each is reached, what is wrong when it is not, and
//! whether the connection is kept while no screen shows. A phone has no server of its own, and
//! nothing but Tailscale carries a connection. `android.rs` keeps it alive.
//!
//! `VANISH_PHONE=1` gives a development build on a PC the same behavior, for tests.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};
use vanish_client::{Client, Phase, Reach, ServerKey, ServerSnapshot, ServerTarget, Trouble};
use vanish_launch::PORT;

#[cfg(target_os = "android")]
use crate::android as device;
use crate::live::{self, LiveValue};

/// A PC has none of the ways of a phone: it is always reached and never put aside.
#[cfg(not(target_os = "android"))]
mod device {
    use std::path::PathBuf;

    use vanish_client::Client;

    use super::Way;

    pub fn dir() -> Option<PathBuf> {
        crate::folder(nsh_core::data_dir())
    }

    pub const fn way() -> Way {
        Way::Open
    }

    pub const fn look_again() {}

    pub fn routes() -> vanish_client::discovery::Routes {
        vanish_client::discovery::Routes::default()
    }

    pub const fn keep(_: bool) -> bool {
        true
    }

    pub const fn say(_: &Client) {}
}

const FILE: &str = "phone.json";

/// Whether this app is a phone's.
pub fn on_phone() -> bool {
    cfg!(target_os = "android")
        || (cfg!(debug_assertions) && std::env::var("VANISH_PHONE").is_ok_and(|on| on == "1"))
}

/// What leads to the computers right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum Way {
    #[default]
    Open,
    NoNetwork,
    TailscaleOff,
}

impl Way {
    /// Why nothing is reached, when that is why.
    pub const fn problem(self) -> Option<&'static str> {
        match self {
            Self::Open => None,
            Self::NoNetwork => Some("No network"),
            Self::TailscaleOff => Some("Tailscale is off"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Saved {
    pub computers: Vec<SavedComputer>,
    /// Keep the connection while no screen shows, and tell what happens.
    pub stay_connected: bool,
    pub notices: Notices,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedComputer {
    pub id: String,
    /// What answered the address check, before the first WebSocket opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<String>,
    /// `host:port`.
    pub address: String,
    pub label: String,
}

/// How the notifications of the closed app are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Notices {
    pub sound: bool,
    /// Not when an agent only finished.
    pub only_when_needed: bool,
}

impl Default for Notices {
    fn default() -> Self {
        Self {
            sound: true,
            only_when_needed: false,
        }
    }
}

impl SavedComputer {
    pub fn target(&self) -> ServerTarget {
        let key = ServerKey::new(&self.id);
        let mut target = ServerTarget::new(key, &self.label, format!("ws://{}", self.address));
        target.reach = Reach::Tailnet;
        target.environment_id.clone_from(&self.environment_id);
        target
    }

    fn edit(
        &mut self,
        address: String,
        label: String,
        known: Option<String>,
        answer: Option<String>,
    ) -> Result<bool, &'static str> {
        let expected = self.environment_id.as_ref().or(known.as_ref());
        if expected.zip(answer.as_ref()).is_some_and(|(a, b)| a != b) {
            return Err(
                "A different Vanish server answered. Remove this connection and add the new server separately.",
            );
        }
        let before = self.clone();
        self.environment_id = expected.cloned();
        self.address = address;
        if !label.is_empty() {
            self.label = label;
        }
        Ok(*self != before)
    }
}

static SAVED: Mutex<Option<Saved>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Saved>> {
    SAVED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn file() -> Option<PathBuf> {
    Some(device::dir()?.join(FILE))
}

fn read() -> Saved {
    if crate::Live::fixtures() {
        return Saved::default();
    }
    let Some(text) = file().and_then(|file| std::fs::read_to_string(file).ok()) else {
        return Saved::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|error| {
        eprintln!("vanish: {FILE} could not be read: {error}");
        Saved::default()
    })
}

/// The computers and settings of this phone.
pub fn saved() -> Saved {
    lock().get_or_insert_with(read).clone()
}

fn write(saved: &Saved) -> Result<(), String> {
    if crate::Live::fixtures() {
        return Ok(());
    }
    let failed = |error: std::io::Error| format!("The phone could not save this: {error}");
    let file = file().ok_or("The phone gave the app no folder.")?;
    let new = file.with_extension("new");
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    let text = serde_json::to_vec_pretty(saved).map_err(|error| error.to_string())?;
    std::fs::write(&new, text).map_err(failed)?;
    std::fs::rename(new, file).map_err(failed)
}

fn change<T>(change: impl FnOnce(&mut Saved) -> T) -> Result<T, String> {
    let mut held = lock();
    let mut saved = held.get_or_insert_with(read).clone();
    let result = change(&mut saved);
    if held.as_ref() != Some(&saved) {
        write(&saved)?;
        *held = Some(saved);
    }
    Ok(result)
}

/// The first screen of this run shows.
pub fn start(client: &Client) {
    // A phone's client has its computers before it has a screen.
    if !cfg!(target_os = "android") {
        connect(client);
    }
    keep();
}

/// Connects to every saved computer.
pub fn connect(client: &Client) {
    client.set_remote_servers(
        saved()
            .computers
            .iter()
            .map(SavedComputer::target)
            .collect(),
    );
}

/// `host:port` from what was typed or pasted: a name, an address, or a link to one. The port in
/// the text counts more than the one beside it.
fn authority(host: &str, port: &str) -> Option<String> {
    let host = host.trim();
    let host = host.split_once("://").map_or(host, |(_, rest)| rest);
    let host = host.split(['/', '?', '#']).next()?.trim_end_matches('.');
    let (host, own) = match host.strip_prefix('[') {
        Some(rest) => {
            let (host, after) = rest.split_once(']')?;
            (host, after.strip_prefix(':'))
        }
        // More than one colon is an IPv6 address without brackets.
        None if host.matches(':').count() == 1 => {
            let (host, port) = host.split_once(':')?;
            (host, Some(port))
        }
        None => (host, None),
    };
    let port = match own.unwrap_or(port).trim() {
        "" => PORT,
        typed => typed.parse().ok().filter(|port| *port > 0)?,
    };
    let v6 = host.contains(':');
    let fits = |c: char| c.is_ascii_alphanumeric() || "-._".contains(c) || (v6 && c == ':');
    if host.is_empty() || !host.chars().all(fits) {
        return None;
    }
    let host = host.to_ascii_lowercase();
    Some(if v6 {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    })
}

/// How the connection to a computer stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComputerPhase {
    Connecting,
    Connected,
    Reconnecting,
    Failed,
}

/// A computer this phone works with.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Computer {
    /// Also the name of its server everywhere else.
    pub id: String,
    pub label: String,
    /// As it was typed, with the port only when it is not the usual one.
    pub address: String,
    pub phase: ComputerPhase,
    /// Why there is no connection, as text for the user.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComputerList {
    pub computers: Vec<Computer>,
    pub way: Way,
    /// The connection is kept while the app is not on screen.
    pub stay_connected: bool,
}

/// What stands in the way of a computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ComputerProblem {
    /// What was typed is no name and no address.
    Address,
    NoNetwork,
    TailscaleOff,
    UnknownName,
    NotTailscale,
    /// The computer is on and nothing listens at the port.
    NoServer,
    NoAnswer,
    NotVanish,
    /// Vanish runs there and answers only to another name of the computer.
    OtherName,
    /// Vanish runs there and says why this phone may not connect.
    NotLetIn,
}

impl From<&Trouble> for ComputerProblem {
    fn from(trouble: &Trouble) -> Self {
        match trouble {
            Trouble::UnknownName => Self::UnknownName,
            Trouble::NotTailnet => Self::NotTailscale,
            Trouble::Refused => Self::NoServer,
            Trouble::Silent => Self::NoAnswer,
            Trouble::NotVanish => Self::NotVanish,
            Trouble::OtherName => Self::OtherName,
            Trouble::NotLetIn(_) => Self::NotLetIn,
        }
    }
}

/// What came of asking an address.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComputerAnswer {
    pub problem: Option<ComputerProblem>,
    /// The server's own words about it.
    pub said: Option<String>,
    /// The computer's own name.
    pub name: Option<String>,
    pub environment_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct NearbyComputer {
    pub host: String,
    pub port: String,
    pub name: String,
    pub environment_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ComputerSearch {
    pub way: Way,
    pub looking: bool,
    pub found: Vec<NearbyComputer>,
}

impl ComputerSearch {
    fn offer(&mut self, computer: vanish_client::discovery::Computer, known: &Saved) -> bool {
        let address = computer.address.to_string();
        if known.computers.iter().any(|saved| {
            saved.address == address
                || saved.environment_id.as_ref() == Some(&computer.environment_id)
        }) {
            return false;
        }
        self.found.push(NearbyComputer {
            host: computer.address.ip().to_string(),
            port: computer.address.port().to_string(),
            name: computer.name,
            environment_id: computer.environment_id,
        });
        self.found.sort_by(|a, b| a.name.cmp(&b.name));
        true
    }
}

thread_local! {
    static SHOWN: LiveValue<ComputerList> = LiveValue::new(
        |changes| changes.server_list || changes.servers.values().any(|server| server.connection),
        |client| list(Some(client)),
    );
}

/// The address as a person would type it.
fn short(address: &str) -> &str {
    address
        .strip_suffix(&format!(":{PORT}"))
        .unwrap_or(address)
        .trim_matches(['[', ']'])
}

/// Why this computer is not connected, as text for the user.
pub fn problem(server: &ServerSnapshot) -> Option<String> {
    let failure = server.connection.failure.as_ref();
    match server.connection.phase {
        Phase::Connected => None,
        _ => failure.map(|failure| failure.message.clone()),
    }
}

fn list(client: Option<&Client>) -> ComputerList {
    let saved = saved();
    let way = device::way();
    let computers = saved.computers.into_iter().map(|computer| {
        let server = client.and_then(|client| client.server(&ServerKey::new(&computer.id)));
        let phase = match server.as_ref().map(|server| server.connection.phase) {
            Some(Phase::Connected) => ComputerPhase::Connected,
            None if client.is_none() => ComputerPhase::Connected,
            Some(Phase::Reconnecting) => ComputerPhase::Reconnecting,
            Some(Phase::Error | Phase::Unsupported) => ComputerPhase::Failed,
            _ if way != Way::Open => ComputerPhase::Reconnecting,
            _ => ComputerPhase::Connecting,
        };
        let own = server.as_deref().and_then(problem);
        Computer {
            problem: way.problem().map(str::to_owned).or(own),
            address: short(&computer.address).to_owned(),
            id: computer.id,
            label: computer.label,
            phase,
        }
    });
    ComputerList {
        computers: computers.collect(),
        way,
        stay_connected: saved.stay_connected,
    }
}

/// The computers this phone works with.
#[module]
pub struct Computers;

#[module]
impl Computers {
    /// The port a server uses unless told otherwise.
    pub fn usual_port() -> u32 {
        u32::from(PORT)
    }

    /// All of them.
    pub fn now() -> ComputerList {
        // Sample screens add their computer before mounting and never start a client.
        if crate::Live::fixtures() {
            return list(None);
        }
        SHOWN.with(LiveValue::now)
    }

    /// Hears every later state.
    pub fn on_change(#[args(list)] listener: Callback<ComputerList>) -> Stop {
        SHOWN.with(|shown| shown.on_change(listener))
    }

    /// Only while the form is visible. Saving still takes a separate tap.
    pub fn discover(#[args(search)] listener: Callback<ComputerSearch>) -> Stop {
        let mut search = ComputerSearch::default();
        if crate::Live::fixtures() || !cfg!(target_os = "android") {
            live::tell(&listener, search);
            return Stop::new(|| {});
        }
        device::look_again();
        search.way = device::way();
        let routes = device::routes();
        if !routes.connected() && search.way == Way::Open {
            search.way = Way::TailscaleOff;
        }
        let Some(client) = live::client().filter(|_| search.way == Way::Open) else {
            live::tell(&listener, search);
            return Stop::new(|| {});
        };
        let mut answers = client.discover(routes);
        let known = saved();
        let work = live::keep_running(async move {
            search.looking = true;
            live::tell(&listener, search.clone());
            while let Some(computer) = answers.recv().await {
                if search.offer(computer, &known) {
                    live::tell(&listener, search.clone());
                }
            }
            search.looking = false;
            live::tell(&listener, search);
        });
        Stop::new(move || work.cancel())
    }

    /// Asks an address once whether Vanish runs there. Nothing is kept.
    pub async fn ask(host: String, port: String) -> ComputerAnswer {
        let refused = |problem| ComputerAnswer {
            problem: Some(problem),
            ..ComputerAnswer::default()
        };
        let Some(address) = authority(&host, &port) else {
            return refused(ComputerProblem::Address);
        };
        device::look_again();
        match device::way() {
            Way::Open => {}
            Way::NoNetwork => return refused(ComputerProblem::NoNetwork),
            Way::TailscaleOff => return refused(ComputerProblem::TailscaleOff),
        }
        let url = format!("ws://{address}");
        match live::command(|client| client.look(url, Reach::Tailnet)).await {
            Ok(Ok(found)) => ComputerAnswer {
                problem: None,
                said: None,
                name: Some(found.label),
                environment_id: found.environment_id.map(|id| id.to_string()),
            },
            Ok(Err(trouble)) => ComputerAnswer {
                said: matches!(trouble, Trouble::NotLetIn(_)).then(|| trouble.to_string()),
                ..refused((&trouble).into())
            },
            Err(_) => refused(ComputerProblem::NoAnswer),
        }
    }

    /// Saves a computer and connects to it. Gives its id; an address that is saved already keeps
    /// the one it has.
    pub fn add(
        host: String,
        port: String,
        label: String,
        environment_id: Option<String>,
    ) -> Result<String, String> {
        let address = authority(&host, &port).ok_or("This is not an address.")?;
        let label = match label.trim() {
            "" => address.split(['.', ':']).next().unwrap_or(&address),
            label => label,
        };
        let new = SavedComputer {
            // Never one that was used before: what is kept of a computer goes by its id.
            id: vanish_client::new_id().to_string(),
            label: label.to_owned(),
            environment_id,
            address,
        };
        let (computer, added) = change(|saved| {
            let same = |computer: &&SavedComputer| computer.address == new.address;
            match saved.computers.iter().find(same) {
                Some(known) => (known.clone(), false),
                None => {
                    saved.computers.push(new.clone());
                    (new, true)
                }
            }
        })?;
        if let (true, Some(client)) = (added, live::client()) {
            connect(&client);
            settled(&client);
        }
        Ok(computer.id)
    }

    /// The computer is now called differently or has another address.
    pub fn edit(
        id: String,
        host: String,
        port: String,
        label: String,
        environment_id: Option<String>,
    ) -> Result<(), String> {
        let address = authority(&host, &port).ok_or("This is not an address.")?;
        let label = label.trim().to_owned();
        let known = live::client()
            .and_then(|client| client.server(&ServerKey::new(&id)))
            .and_then(|server| {
                server
                    .config
                    .as_ref()
                    .map(|config| config.environment.environment_id.to_string())
            });
        let changed = change(|saved| {
            let computer = saved
                .computers
                .iter_mut()
                .find(|computer| computer.id == id)
                .ok_or("This computer was removed.")?;
            computer.edit(address, label, known, environment_id)
        })??;
        if let (true, Some(client)) = (changed, live::client()) {
            connect(&client);
            settled(&client);
        }
        Ok(())
    }

    /// Forgets a computer and what the phone has kept of its chats. They stay on the computer.
    pub fn remove(id: String) -> Result<(), String> {
        change(|saved| saved.computers.retain(|computer| computer.id != id))?;
        if let Some(client) = live::client() {
            client.remove_server(ServerKey::new(&id));
            settled(&client);
        }
        Ok(())
    }

    /// Tries again now.
    pub fn retry(id: String) {
        device::look_again();
        if let (Way::Open, Some(client)) = (device::way(), live::client()) {
            client.retry(ServerKey::new(id));
        }
    }

    /// Whether the connection is kept while the app is not on screen, which also is what its
    /// notifications come from. False when the system did not allow it.
    pub fn stay_connected(on: bool) -> bool {
        if let Err(error) = change(|saved| saved.stay_connected = on) {
            eprintln!("vanish: {error}");
            return false;
        }
        let kept = keep();
        SHOWN.with(LiveValue::refresh);
        kept
    }

    /// How the notifications of the closed app are.
    pub fn set_notices(sound: bool, only_when_needed: bool) {
        let notices = Notices {
            sound,
            only_when_needed,
        };
        if saved().notices != notices
            && let Err(error) = change(|saved| saved.notices = notices)
        {
            eprintln!("vanish: {error}");
        }
    }
}

/// Without a computer there is nothing to stay connected to.
fn keep() -> bool {
    device::keep(wants_service())
}

pub(crate) fn wants_service() -> bool {
    let saved = saved();
    saved.stay_connected && !saved.computers.is_empty()
}

fn settled(client: &Client) {
    keep();
    device::say(client);
    SHOWN.with(LiveValue::refresh);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn discovery_hides_saved_addresses_and_identities_and_keeps_custom_ports() {
        let known = Saved {
            computers: vec![SavedComputer {
                id: "local-key".to_owned(),
                label: "My PC".to_owned(),
                address: "100.72.11.3:8264".to_owned(),
                environment_id: Some("pc".to_owned()),
            }],
            ..Saved::default()
        };
        let pc = |address: &str, id: &str| vanish_client::discovery::Computer {
            address: address.parse().unwrap(),
            name: "Desktop".to_owned(),
            environment_id: id.to_owned(),
        };
        let mut search = ComputerSearch::default();
        assert!(!search.offer(pc("100.72.11.3:8264", "new"), &known));
        assert!(!search.offer(pc("100.72.11.6:8264", "pc"), &known));
        assert!(search.offer(pc("[fd7a:115c:a1e0::3]:9100", "new"), &known));
        assert_eq!(search.found.len(), 1);
        assert_eq!(search.found[0].host, "fd7a:115c:a1e0::3");
        assert_eq!(search.found[0].port, "9100");
    }

    #[test]
    fn whatever_names_a_computer_is_understood() {
        for (typed, port, meant) in [
            ("pc", "", "pc:8264"),
            (" Desk.tail1.ts.net. ", "8264", "desk.tail1.ts.net:8264"),
            ("100.64.0.2", "9000", "100.64.0.2:9000"),
            ("pc:9000", "8264", "pc:9000"),
            ("http://pc:9000/chat?x", "", "pc:9000"),
            ("fd7a:115c:a1e0::1", "", "[fd7a:115c:a1e0::1]:8264"),
            ("[fd7a:115c:a1e0::1]:9", "", "[fd7a:115c:a1e0::1]:9"),
        ] {
            assert_eq!(authority(typed, port).as_deref(), Some(meant), "{typed}");
        }
        for typed in ["", "my pc", "pc:port", "pc:0", "pc:99999", "[fd7a", "a@b"] {
            assert_eq!(authority(typed, ""), None, "{typed}");
        }
        assert_eq!(short("pc:8264"), "pc");
        assert_eq!(short("pc:9000"), "pc:9000");
        assert_eq!(short("[fd7a::1]:8264"), "fd7a::1");
    }

    #[test]
    fn an_address_or_label_edit_keeps_the_saved_computer_identity() {
        let mut old: SavedComputer =
            serde_json::from_str(r#"{"id":"known","address":"pc:8264","label":"Desk"}"#).unwrap();
        assert!(old.target().environment_id.is_none());
        let original = Some("original".to_owned());
        let other = Some("other".to_owned());
        let address = "pc:8264".to_owned();
        assert!(
            old.edit(
                address.clone(),
                String::new(),
                original.clone(),
                other.clone()
            )
            .is_err()
        );
        assert!(old.target().environment_id.is_none());
        assert!(
            old.edit(
                address,
                "New name".into(),
                original.clone(),
                original.clone()
            )
            .unwrap()
        );
        assert_eq!(old.label, "New name");
        let mut loaded: SavedComputer =
            serde_json::from_slice(&serde_json::to_vec(&old).unwrap()).unwrap();
        let renamed = "renamed:8264".to_owned();
        assert!(
            loaded
                .edit(renamed.clone(), "Wrong".into(), None, other)
                .is_err()
        );
        assert_eq!(loaded, old);
        assert!(loaded.edit(renamed, String::new(), None, original).unwrap());
        assert_eq!(loaded.address, "renamed:8264");
        assert_eq!(loaded.label, old.label);
        let target = loaded.target();
        assert_eq!(target.environment_id.as_deref(), Some("original"));
        assert_eq!(target.reach, Reach::Tailnet);
        assert_eq!(target.key, old.target().key);
    }
}
