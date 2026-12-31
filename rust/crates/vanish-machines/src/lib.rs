//! The computers the app works with: this one, its WSL distributions, the owner's others over
//! Tailscale, and servers over SSH. It keeps their list, holds the SSH tunnels open and says at which address each one is; the
//! app gives those addresses to `vanish-client`, which does the talking.
//!
//! Everything runs on one thread of its own that sleeps while nothing happens: Tailscale and other
//! computers are only asked when somebody calls [`Machines::refresh`].

mod diagnosis;
mod environment;
mod hub;
mod saved;

use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::thread::JoinHandle;

use tokio::sync::{mpsc, oneshot};
pub use vanish_ssh::{
    Deployment, DiscoveredHost, HostSource, ServerBinaries, SshOptions, SshTarget,
};

pub use crate::diagnosis::{Diagnosis, Hop, HopResult};
use crate::hub::{Hub, Job};
pub use crate::saved::LOCAL;
pub use vanish_tailnet::program as tailscale_program;

pub struct Options {
    /// Where the list is kept.
    pub file: PathBuf,
    /// The server builds that can be put on an SSH server.
    pub binaries: ServerBinaries,
    pub ssh: SshOptions,
    /// The program `ssh` runs to ask for a password. Without it such servers cannot be used.
    pub askpass: Option<PathBuf>,
    /// Whose `.ssh` folder names known servers.
    pub home: Option<PathBuf>,
    /// From [`tailscale_program`]. Without it Tailscale counts as not installed.
    pub tailscale: Option<PathBuf>,
    /// Whether the WSL distributions of this computer are listed.
    pub wsl: bool,
    /// Called on this crate's thread when [`Machines::snapshot`] has something new.
    pub on_change: Box<dyn Fn() + Send + Sync>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineKind {
    Local,
    Tailscale,
    Ssh,
    /// A WSL distribution of this computer; its address is its name.
    Wsl,
}

/// How far the way to a computer is. Whether its server then answers is the client's to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Way {
    /// Not wanted.
    Off,
    /// Tailscale says the computer is switched off or away.
    Offline,
    Connecting,
    Open,
    Reconnecting {
        attempt: u32,
        /// Milliseconds since 1970; none while an attempt runs.
        retry_at: Option<u64>,
        diagnosis: Diagnosis,
    },
    /// Waits for [`Machines::retry`].
    Failed(Diagnosis),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    /// What answered the first time this computer was chosen.
    pub environment_id: Option<String>,
    pub kind: MachineKind,
    pub label: String,
    pub address: String,
    pub enabled: bool,
    pub pinned: bool,
    /// How much of the new work it gets: 100 preferred, 50 normal, 25 less, 0 none by itself.
    pub weight: u8,
    pub way: Way,
    /// The `ws://` address of its server while there is a way; none for this computer.
    pub url: Option<String>,
    /// Changes each time a tunnel opens, even on the same local port.
    pub link_generation: u64,
    pub version: Option<String>,
    /// Vanish was put there by this app, which can stop, update and remove it.
    pub managed: bool,
    /// What Claude needs is on its way there.
    pub sending_claude: bool,
    /// The connection works but the last attempt to supply the worker failed.
    pub retry_claude: bool,
    /// Whether an answer of Vanish was seen there; none when nobody asked.
    pub has_vanish: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailscalePhase {
    On,
    Off,
    Missing,
}

/// A question `ssh` asks the person. The answer goes to `ssh` and is not written anywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub id: u64,
    pub destination: String,
    /// As `ssh` words it.
    pub text: String,
    /// Whether the answer must not be readable on the screen.
    pub masked: bool,
    /// 2 or more: the last answer was wrong.
    pub attempt: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub machines: Vec<Machine>,
    /// None until somebody asked.
    pub tailscale: Option<(TailscalePhase, Option<String>)>,
    pub load_balancing: bool,
    pub prompts: Vec<Prompt>,
    /// Why the list could not be read. It is then empty and nothing overwrites the file.
    pub error: Option<String>,
}

/// What is on an SSH server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub address: String,
    pub platform: &'static str,
    /// The version of the server that lies there, running or not.
    pub installed: Option<String>,
    pub running: bool,
    /// The label of the computer in the list that this one is.
    pub same_as: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum MachineError {
    #[error(transparent)]
    Ssh(#[from] vanish_ssh::SshError),
    #[error(transparent)]
    Target(#[from] vanish_ssh::TargetError),
    #[error("The servers ssh knows could not be read: {0}")]
    Hosts(#[from] vanish_ssh::DiscoveryError),
    #[error("The list of computers could not be read: {0}")]
    Read(String),
    #[error("The list of computers could not be saved: {0}")]
    Save(#[source] std::io::Error),
    #[error("{0} is in the list already.")]
    Known(String),
    #[error("That computer is not in the list any more.")]
    Gone,
    #[error("This only works for a server over SSH or in WSL.")]
    NotSsh,
    #[error("Cancelled.")]
    Cancelled,
    #[error("The thread for other computers could not be started: {0}")]
    Thread(#[source] std::io::Error),
}

/// The outcome of a command. It runs also when nobody waits for it.
pub struct Answer<T>(oneshot::Receiver<Result<T, MachineError>>);

impl<T> Future for Answer<T> {
    type Output = Result<T, MachineError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0)
            .poll(cx)
            .map(|answer| answer.unwrap_or(Err(MachineError::Cancelled)))
    }
}

pub(crate) type Latest = Arc<Mutex<Arc<Snapshot>>>;

/// Dropping it closes the tunnels. The servers at their other ends keep running.
pub struct Machines {
    jobs: Option<mpsc::UnboundedSender<Job>>,
    latest: Latest,
    thread: Option<JoinHandle<()>>,
}

impl Machines {
    /// Reads the list on the manager thread, before acting on any command.
    /// The first change reports the saved list or why it could not be opened.
    ///
    /// # Errors
    /// When the thread cannot be started.
    pub fn start(options: Options) -> Result<Self, MachineError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(MachineError::Thread)?;
        let latest = Latest::default();
        let first = Arc::clone(&latest);
        let (jobs, work) = mpsc::unbounded_channel();
        let thread = std::thread::Builder::new()
            .name("vanish-machines".to_owned())
            .spawn(move || {
                let (prompts, asked) = mpsc::channel(8);
                let Some(hub) = Hub::new(options, first, prompts) else {
                    return;
                };
                tokio::task::LocalSet::new().block_on(&runtime, hub::run(hub, work, asked));
            })
            .map_err(MachineError::Thread)?;
        Ok(Self {
            jobs: Some(jobs),
            latest,
            thread: Some(thread),
        })
    }

    /// Empty until the first change. Even a new list contains this computer.
    #[must_use]
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn ask<T, F>(&self, work: impl FnOnce(std::rc::Rc<Hub>) -> F + Send + 'static) -> Answer<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, MachineError>> + 'static,
    {
        let (send, receive) = oneshot::channel();
        if let Some(jobs) = &self.jobs {
            // Refused only once the thread is gone; the answer then says cancelled.
            let _ = jobs.send(Box::new(move |hub| {
                let work = work(hub);
                tokio::task::spawn_local(async move {
                    // Nobody may be waiting any more.
                    let _ = send.send(work.await);
                });
            }));
        }
        Answer(receive)
    }

    /// Asks Tailscale for the owner's computers and each of them for Vanish, and Windows for its WSL
    /// distributions.
    pub fn refresh(&self) -> Answer<()> {
        self.ask(hub::refresh)
    }

    /// The servers named in the user's ssh config and known hosts.
    pub fn hosts(&self) -> Answer<Vec<DiscoveredHost>> {
        self.ask(hub::hosts)
    }

    /// Signs in over SSH and looks, without changing anything there.
    pub fn probe(&self, target: SshTarget) -> Answer<Found> {
        self.ask(move |hub| hub::probe(hub, target))
    }

    /// Gives up a running [`Self::probe`] or [`Self::add_ssh`].
    pub fn cancel_probe(&self) {
        drop(self.ask(async |hub| {
            hub.cancel_probe();
            Ok(())
        }));
    }

    /// Puts Vanish there if needed, starts it and connects; then the server is in the list. The
    /// answer is its id.
    pub fn add_ssh(&self, target: SshTarget, label: String) -> Answer<String> {
        self.ask(move |hub| hub::add_ssh(hub, target, label))
    }

    /// Keeps a server without connecting to it: it is off until the user switches it on. `alias`
    /// counts only when ssh's config knows it. Answers with its id, and whether it is new.
    pub fn save_ssh(&self, target: SshTarget, label: String) -> Answer<(String, bool)> {
        self.ask(move |hub| hub::save_ssh(hub, target, label))
    }

    pub fn set_enabled(&self, id: String, enabled: bool) -> Answer<()> {
        self.ask(move |hub| hub::set_enabled(hub, id, enabled))
    }

    /// Keep a first confirmed identity, without reviving a computer removed in the meantime.
    pub fn remember_environment(&self, id: String, environment: String) -> Answer<()> {
        self.ask(move |hub| hub::remember_environment(hub, id, environment))
    }

    pub fn set_pinned(&self, id: String, pinned: bool) -> Answer<()> {
        self.ask(move |hub| hub::change(hub, id, move |machine| machine.pinned = pinned))
    }

    pub fn set_weight(&self, id: String, weight: u8) -> Answer<()> {
        self.ask(move |hub| hub::change(hub, id, move |machine| machine.weight = weight.min(100)))
    }

    /// An empty label brings back the computer's own name.
    pub fn rename(&self, id: String, label: String) -> Answer<()> {
        self.ask(move |hub| {
            hub::change(hub, id, move |machine| {
                label.trim().clone_into(&mut machine.label)
            })
        })
    }

    pub fn set_load_balancing(&self, enabled: bool) -> Answer<()> {
        self.ask(move |hub| hub::set_load_balancing(hub, enabled))
    }

    /// Tries again now.
    pub fn retry(&self, id: String) -> Answer<()> {
        self.ask(async move |hub| hub.retry(&id))
    }

    /// Sends what Claude needs to a server that this app put there and that is connected, unless it
    /// has it. Automatic checks run once per connection. Only a user retry repeats a failure.
    /// Returns true if the server needs to check its accounts again.
    pub fn ensure_claude(&self, id: String, retry: bool) -> Answer<bool> {
        self.ask(move |hub| hub::ensure_claude(hub, id, retry))
    }

    /// Stops the server there with its agents and starts this app's version.
    pub fn update(&self, id: String) -> Answer<()> {
        self.ask(move |hub| hub::update(hub, id))
    }

    /// Stops the server there with its agents, for an app that is about to quit: the computer stays
    /// switched on, and the next start of the app starts the server again.
    pub fn end(&self, id: String) -> Answer<()> {
        self.ask(move |hub| hub::end(hub, id))
    }

    /// Stops the server there with its agents and switches the computer off in the list.
    pub fn stop(&self, id: String) -> Answer<()> {
        self.ask(move |hub| hub::stop(hub, id))
    }

    /// Takes it from the list, with `uninstall` also Vanish from the computer. Projects and chats
    /// stay there.
    pub fn remove(&self, id: String, uninstall: bool) -> Answer<()> {
        self.ask(move |hub| hub::remove(hub, id, uninstall))
    }

    /// Hands the answer to `ssh`.
    pub fn answer(&self, prompt: u64, text: String) {
        drop(self.ask(async move |hub| {
            hub.answer(prompt, Some(text));
            Ok(())
        }));
    }

    /// Leaves the question unanswered, which gives up the connection.
    pub fn dismiss(&self, prompt: u64) {
        drop(self.ask(async move |hub| {
            hub.answer(prompt, None);
            Ok(())
        }));
    }

    /// The client could not reach the server at the address given: is the tunnel still good?
    pub fn check(&self, id: String) {
        drop(self.ask(async move |hub| {
            hub.check(&id);
            Ok(())
        }));
    }

    /// After the computer slept.
    pub fn resumed(&self) {
        drop(self.ask(async |hub| {
            hub.resumed();
            Ok(())
        }));
    }
}

impl Drop for Machines {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            // A panic there has been printed already.
            let _ = thread.join();
        }
    }
}
