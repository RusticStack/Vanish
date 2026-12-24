//! Android: the connection that outlives the screen.
//!
//! The process has one `vanish-client`. While a screen shows it follows everything; with none
//! it is in [`Mode::Background`]: one quiet connection that only receives notifications. The
//! foreground service (app/android/java) keeps the process for that, reports what Android
//! only tells Java classes, and shows the notifications this module words.

mod jni;
mod tailnet;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use nsh_core::prelude::*;
use vanish_client::{
    Attention, Changes, Client, Mode, Options, Phase, Quiet, ServerKey, ServerTarget, Wake,
};

/// The server's port when only its name is typed.
const PORT: u16 = 3773;

/// The one server of a phone, under the key the app's screens take for their own computer.
const SERVER: &str = crate::server::LOCAL;

/// The background timing: a ping every ten minutes is six wake-ups an hour, and a PC that
/// silently went away is noticed within that. Retries grow to the same pause, and run only
/// while there is a network that leads there.
fn quiet() -> Quiet {
    Quiet {
        keep_alive: Duration::from_secs(10 * 60),
        retry: [5, 30, 2 * 60, 10 * 60].map(Duration::from_secs).to_vec(),
    }
}

struct Host {
    client: Option<Arc<Client>>,
    visible: bool,
    /// Whether a network that is not a tunnel is there.
    network: bool,
    online: bool,
    /// What the service's notification last said.
    shown: String,
    /// Wakes the screen's thread, which then takes the changes itself.
    screen: Option<Box<dyn Fn() + Send>>,
    /// What changed while the screen was hidden, for it to take when it shows again.
    held: Option<Changes>,
}

static HOST: Mutex<Host> = Mutex::new(Host {
    client: None,
    visible: false,
    network: true,
    online: true,
    shown: String::new(),
    screen: None,
    held: None,
});

fn lock() -> MutexGuard<'static, Host> {
    HOST.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read(name: &str) -> Option<String> {
    let text = std::fs::read_to_string(jni::dir()?.join(name)).ok()?;
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

fn write(name: &str, text: &str) {
    let Some(dir) = jni::dir() else { return };
    let path = dir.join(name);
    let done = if text.is_empty() {
        std::fs::remove_file(path).or(Ok(()))
    } else {
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(path, text))
    };
    if let Err(error) = done {
        log::warn!("vanish: {name} not saved: {error}");
    }
}

fn target(name: &str) -> ServerTarget {
    let address = if name.contains(':') {
        name.to_owned()
    } else {
        format!("{name}:{PORT}")
    };
    let label = name.split(':').next().unwrap_or(name);
    ServerTarget::new(ServerKey::new(SERVER), label, format!("ws://{address}"))
}

/// The process's client, for a screen that takes the changes from now on: `wake` is called
/// when some wait, and whoever takes them passes them to [`seen`]. None when the system gives
/// no thread.
pub fn on_screen(wake: impl Fn() + Send + 'static) -> Option<Arc<Client>> {
    let mut host = lock();
    // A client that starts with a screen follows everything from the first connection on.
    host.visible |= host.client.is_none();
    let client = host.start()?;
    host.screen = Some(Box::new(wake));
    host.visible(true);
    Some(client)
}

/// What the screen's thread has to hear: everything since it last looked.
pub fn changes(client: &Client) -> Changes {
    // Taken under the lock, so that nothing newer gets behind what was held back.
    let mut host = lock();
    let new = client.take_changes();
    host.seen(&new);
    match host.held.take() {
        Some(mut all) => {
            all.merge(new);
            all
        }
        None => new,
    }
}

/// The screen says whether it can be seen; the service says so too while it runs.
pub fn set_visible(visible: bool) {
    lock().visible(visible);
}

/// The screen says whether there is a network; the service says so too while it runs.
pub fn set_online(online: bool) {
    lock().network(online);
}

/// Takes the changes while no screen shows, and wakes the screen otherwise. What a hidden
/// screen has to hear is kept for it: it runs nothing while it cannot be seen.
fn drain(woken: Receiver<()>) {
    while woken.recv().is_ok() {
        let mut host = lock();
        if host.visible
            && let Some(screen) = &host.screen
        {
            screen();
            continue;
        }
        let Some(client) = host.client.clone() else {
            continue;
        };
        let mut changes = client.take_changes();
        host.seen(&changes);
        if host.screen.is_some() {
            changes.notifications.clear();
            host.held.get_or_insert_default().merge(changes);
        }
    }
}

impl Host {
    fn start(&mut self) -> Option<Arc<Client>> {
        if let Some(client) = &self.client {
            return Some(client.clone());
        }
        let (wake, woken) = channel();
        std::thread::spawn(move || drain(woken));
        let client = Client::start(Options {
            cache_dir: jni::dir().map(|dir| dir.join("client")),
            creation_source: "mobile",
            on_changes: Box::new(move || {
                let _ = wake.send(());
            }),
            ..Options::default()
        })
        .inspect_err(|error| log::error!("vanish: {error}"))
        .ok()?;
        let client = Arc::new(client);
        self.client = Some(client.clone());
        // Before the server: nothing more than notifications is asked for without a screen.
        if !self.visible {
            client.set_mode(Mode::Background(quiet()));
        }
        if let Some(name) = read("server") {
            self.connect(&name);
        }
        Some(client)
    }

    fn connect(&mut self, name: &str) {
        let Some(client) = self.client.clone() else {
            return;
        };
        client.add_server(target(name));
        self.online = self.network && tailnet::is_up();
        if !self.online {
            client.wake(Wake::Offline);
        }
    }

    fn visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        log::info!("vanish: visible {visible}");
        if let Some(client) = &self.client {
            if visible {
                client.set_mode(Mode::Foreground);
                client.wake(Wake::Foreground);
                if let (Some(screen), Some(_)) = (&self.screen, &self.held) {
                    screen();
                }
            } else {
                client.set_mode(Mode::Background(quiet()));
            }
        }
    }

    /// Android's networks changed: one of them may carry Tailscale.
    fn network(&mut self, network: bool) {
        self.network = network;
        let online = network && tailnet::is_up();
        let changed = online != self.online;
        self.online = online;
        log::info!("vanish: online {online}");
        if let Some(client) = &self.client {
            match (online, changed) {
                (true, true) => client.wake(Wake::Online),
                (true, false) => client.wake(Wake::NetworkChanged),
                (false, true) => client.wake(Wake::Offline),
                (false, false) => {}
            }
        }
        self.say();
    }

    /// The screen came on: a cheap moment to find a connection that silently died.
    fn screen_on(&mut self) {
        if let (Some(client), true) = (&self.client, self.online) {
            client.wake(Wake::Foreground);
        }
    }

    fn seen(&mut self, changes: &Changes) {
        if changes.server_list || changes.servers.values().any(|server| server.connection) {
            self.say();
        }
        for notice in &changes.notifications {
            let tag = format!("{}/{}", notice.server, notice.thread);
            log::info!("vanish: notice {} {:?}", notice.sequence, notice.attention);
            if notice.attention == Attention::Cleared {
                jni::cancel(&tag);
                continue;
            }
            // With the app in front, the app says it itself.
            if self.visible {
                continue;
            }
            let text = match (notice.text.as_str(), notice.attention) {
                ("", Attention::Failed) => "The agent failed.",
                ("", Attention::Limited) => "The usage limit is reached.",
                ("", Attention::Approval) => "The agent needs your approval.",
                ("", Attention::Question) => "The agent has a question.",
                ("", _) => "The agent finished.",
                (text, _) => text,
            };
            jni::notice(&tag, &notice.title, text, &format!("vanish://thread/{tag}"));
        }
    }

    /// What the notification may claim: listening only while connected and able to hear.
    fn text(&self) -> String {
        let server = self
            .client
            .as_ref()
            .and_then(|client| client.server(&ServerKey::new(SERVER)));
        let Some(server) = server else {
            return "Not connected yet".to_owned();
        };
        if !self.online {
            return if self.network {
                "Not connected: Tailscale is off".to_owned()
            } else {
                "Not connected: no network".to_owned()
            };
        }
        if server.notifications_error.is_some() {
            return format!("{} cannot send notifications", server.label);
        }
        match server.connection.phase {
            Phase::Connected => format!("Listening for your agents on {}", server.label),
            Phase::Available | Phase::Connecting => "Not connected: connecting".to_owned(),
            Phase::Reconnecting => "Not connected: reconnecting".to_owned(),
            Phase::Offline => "Not connected: offline".to_owned(),
            Phase::Error | Phase::Unsupported => {
                format!("Not connected: {}", server.connection.text())
            }
        }
    }

    fn say(&mut self) {
        let text = self.text();
        if text != self.shown {
            log::info!("vanish: says {text}");
            jni::update(&text);
            self.shown = text;
        }
    }
}

/// The phone's own settings: which PC, and whether to stay connected with no screen.
#[module]
pub struct Background;

#[module]
impl Background {
    /// The PC's Tailscale name, empty before it was typed.
    pub fn server() -> String {
        read("server").unwrap_or_default()
    }

    /// Saves the PC's name and connects to it; an empty name forgets it.
    pub fn set_server(name: String) {
        let name = name.trim();
        write("server", name);
        let mut host = lock();
        if host.start().is_none() {
            return;
        }
        if let Some(client) = &host.client {
            client.remove_server(ServerKey::new(SERVER));
        }
        if !name.is_empty() {
            host.connect(name);
        }
        drop(host);
        if Self::enabled() {
            jni::service(!name.is_empty());
        }
    }

    /// Whether the connection is kept while no screen is shown.
    pub fn enabled() -> bool {
        read("background").is_some()
    }

    /// Starts or stops the foreground service. False when Android refused to start it.
    pub fn set_enabled(on: bool) -> bool {
        if (!on || read("server").is_some()) && !jni::service(on) && on {
            return false;
        }
        write("background", if on { "on" } else { "" });
        true
    }
}
