//! Android: the connection that outlives the screen.
//!
//! The process has one `vanish-client`. While a screen shows it follows everything; with none
//! it is parked, or in [`Mode::Background`] for notifications while the service runs. The
//! foreground service (app/android/java) keeps the process for that, reports what Android
//! only tells Java classes, and shows the notifications this module words.

mod jni;
pub mod launcher;
mod memory;
pub mod other_apps;
mod tailnet;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use vanish_client::{
    Attention, Changes, Client, Mode, Options, Phase, Quiet, ServerSnapshot, Wake,
};

use crate::computers::{self, Way};

pub use jni::{cancel, dir, in_sample, routes, toggle_sample};

/// The service starts with the phone while this file is there; a class of Java's asks for it.
const KEPT: &str = "background";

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
    /// The user is in the app. Behind the list of recent apps or the pulled down shade it is
    /// visible and tells nothing itself.
    in_front: bool,
    /// Whether a network that is not a tunnel is there.
    network: bool,
    online: bool,
    /// The service runs.
    kept: bool,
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
    in_front: false,
    network: true,
    online: true,
    kept: false,
    shown: String::new(),
    screen: None,
    held: None,
});

fn lock() -> MutexGuard<'static, Host> {
    HOST.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether something leads to the computers. The emulator's own has no tailnet.
fn tailnet_up() -> bool {
    let emulated = |computer: &computers::SavedComputer| computer.address.starts_with("10.0.2.2:");
    tailnet::is_up()
        || (cfg!(debug_assertions) && computers::saved().computers.iter().any(emulated))
}

/// What leads to the computers right now.
pub fn way() -> Way {
    lock().way()
}

/// Asks the phone again: Tailscale can come and go without a word while no service runs.
pub fn look_again() {
    let mut host = lock();
    let network = host.network;
    host.network(network);
}

/// Keeps the connection while no screen shows, or stops that. False when Android refused.
pub fn keep(on: bool) -> bool {
    // Both activities share the boot flag. Only the paired one can change it.
    if in_sample() {
        return false;
    }
    // Asked for again it would start over, and say for a moment that nothing is connected.
    let kept = lock().kept;
    if on && !jni::notifications_enabled() {
        lock().set_kept(false);
        if kept {
            jni::service(false);
        }
        return false;
    }
    if !on {
        lock().set_kept(false);
    }
    if on != kept && !jni::service(on) && on {
        return false;
    }
    let Some(dir) = dir() else { return false };
    let file = dir.join(KEPT);
    let done = if on {
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(file, "on"))
    } else {
        std::fs::remove_file(file).or(Ok(()))
    };
    if let Err(error) = done {
        log::warn!("vanish: {KEPT} not saved: {error}");
    }
    true
}

/// The computers changed: the service's notification follows.
pub fn say(_: &Client) {
    lock().say();
}

/// The process's client, for a screen that takes the changes from now on: `wake` is called
/// when some wait, and whoever takes them passes them to [`seen`]. None when the system gives
/// no thread.
pub fn on_screen(wake: impl Fn() + Send + 'static) -> Option<Arc<Client>> {
    let mut host = lock();
    // A client that starts with a screen follows everything from the first connection on.
    host.visible |= host.client.is_none();
    let client = host.start()?;
    // The client says once that changes wait, and may have said it to a screen that is gone.
    wake();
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
    let mut host = lock();
    let restored = visible && !host.visible && !host.kept;
    host.visible(visible);
    // Tailscale may have been switched on or off meanwhile.
    if visible {
        let network = host.network;
        host.network(network);
    }
    drop(host);
    if restored && computers::wants_service() {
        // Android may have granted notifications in system settings while we were away.
        keep(true);
    }
}

/// The screen says whether the user is in the app.
pub fn set_in_front(in_front: bool) {
    lock().in_front = in_front;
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
    fn background(&self) -> Mode {
        if self.kept && jni::notifications_enabled() {
            Mode::Background(quiet())
        } else {
            Mode::Parked
        }
    }

    fn set_kept(&mut self, kept: bool) {
        self.kept = kept;
        if !self.visible
            && let Some(client) = &self.client
        {
            client.set_mode(self.background());
        }
    }

    fn start(&mut self) -> Option<Arc<Client>> {
        if let Some(client) = &self.client {
            return Some(client.clone());
        }
        let (wake, woken) = channel();
        std::thread::spawn(move || drain(woken));
        let client = Client::start(Options {
            cache_dir: jni::dir().map(|dir| dir.join("client")),
            state_dir: jni::dir().map(|dir| dir.join("pending")),
            creation_source: "mobile",
            saves_power: jni::saves_power,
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
            client.set_mode(self.background());
        }
        computers::connect(&client);
        self.online = self.network && tailnet_up();
        if !self.online {
            client.wake(Wake::Offline);
        }
        Some(client)
    }

    fn visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.in_front &= visible;
        log::info!("vanish: visible {visible}");
        if visible {
            memory::cancel();
        }
        if let Some(client) = &self.client {
            if visible {
                client.set_mode(Mode::Foreground);
                client.wake(Wake::Foreground);
                if let (Some(screen), Some(_)) = (&self.screen, &self.held) {
                    screen();
                }
            } else {
                client.set_mode(self.background());
                memory::give_back();
            }
        }
    }

    /// Android's networks changed: one of them may carry Tailscale.
    fn network(&mut self, network: bool) {
        let reason = network != self.network;
        self.network = network;
        let online = network && tailnet_up();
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
        // Why there is no connection is on the screen too.
        if (reason || changed) && self.visible && self.screen.is_some() {
            self.held.get_or_insert_default().server_list = true;
            if let Some(screen) = &self.screen {
                screen();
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
        let mut saved = None;
        for notice in &changes.notifications {
            let tag = format!("{}/{}", notice.server, notice.thread);
            log::info!("vanish: notice {} {:?}", notice.sequence, notice.attention);
            if notice.attention == Attention::Cleared {
                jni::cancel(&tag);
                continue;
            }
            // With the user in the app, the app says it itself.
            if self.in_front {
                continue;
            }
            let told = |client: &Arc<Client>| crate::alerts::is_told(client, notice);
            if !self.client.as_ref().is_some_and(told) {
                continue;
            }
            let saved = saved.get_or_insert_with(computers::saved);
            let finished = notice.attention == Attention::Finished;
            if !saved.stay_connected || (finished && saved.notices.only_when_needed) {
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
            // A chat on a server that this device does not reach has nothing to open.
            let (title, link) = match &notice.origin {
                Some(origin) => (
                    format!("{} · {origin}", notice.title),
                    "vanish://home".to_owned(),
                ),
                None => (notice.title.clone(), format!("vanish://thread/{tag}")),
            };
            jni::notice(&tag, &title, text, &link, saved.notices.sound);
        }
    }

    const fn way(&self) -> Way {
        match (self.network, self.online) {
            (false, _) => Way::NoNetwork,
            (true, false) => Way::TailscaleOff,
            (true, true) => Way::Open,
        }
    }

    /// What the notification may claim: listening only while connected and able to hear.
    fn text(&self) -> String {
        let servers = self.client.as_ref().map(|client| client.servers());
        let servers = servers.unwrap_or_default();
        if servers.is_empty() {
            return "Not connected yet".to_owned();
        }
        if let Some(problem) = self.way().problem() {
            return format!("Not connected: {problem}");
        }
        let hears = |server: &ServerSnapshot| {
            server.connection.phase == Phase::Connected && server.notifications_error.is_none()
        };
        let (heard, silent): (Vec<_>, Vec<_>) = servers.iter().partition(|server| hears(server));
        match (heard.as_slice(), silent.as_slice()) {
            ([], [server]) => match server.connection.phase {
                Phase::Connected => format!("{} cannot send notifications", server.label),
                Phase::Available | Phase::Connecting | Phase::Offline => {
                    format!("Connecting to {}", server.label)
                }
                _ => match computers::problem(server) {
                    Some(problem) => format!("{} is not connected: {problem}", server.label),
                    None => format!("Connecting to {}", server.label),
                },
            },
            ([], silent) => format!("Not connected: {}", names(silent)),
            (heard, []) => format!("Listening for your agents on {}", names(heard)),
            (heard, silent) => format!(
                "Listening for your agents on {}. Not connected: {}",
                names(heard),
                names(silent)
            ),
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

fn names(servers: &[&Arc<ServerSnapshot>]) -> String {
    let names: Vec<&str> = servers.iter().map(|server| server.label.as_str()).collect();
    match names.as_slice() {
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
        [] => String::new(),
    }
}
