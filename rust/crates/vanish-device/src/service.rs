//! The devices of the computer, and which chats show them.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;
use vanish_contracts::{
    DateTimeUtc, DeviceError, DeviceErrorReason as Reason, DeviceKind, DeviceServiceState,
    DeviceSession, DeviceState, DeviceSummary, ThreadId,
};
use vanish_device_wire::Open;
use vanish_rpc::ws::WebSocket;

use crate::adb::{Adb, AdbError, Listed};
use crate::avd::{self, Avd};
use crate::emulator::{self, Endpoint, Start};
use crate::error::{failed, not_found, problem};
use crate::screen::{self, Screen, Screens};
use crate::sdk::Sdk;

/// A slow computer needs two minutes for a first start.
const START_WITHIN: Duration = Duration::from_secs(240);
const STOP_WITHIN: Duration = Duration::from_secs(45);
/// A device that is there answers in a tenth of this.
const LEARN_WITHIN: Duration = Duration::from_secs(3);
const LEARN_AGAIN: Duration = Duration::from_secs(1);
const LEARN_TIMES: usize = 5;
const SLOWEST_RETRY: Duration = Duration::from_secs(30);

type Variables = Box<dyn Fn(&str) -> Option<OsString> + Send + Sync>;

pub struct DevicesOptions {
    /// Where the output of started emulators goes.
    pub logs: PathBuf,
    /// Reads a variable of the user's environment.
    pub variables: Variables,
}

/// A handle; clones are the same devices.
#[derive(Clone)]
pub struct Devices(Arc<Inner>);

struct Inner {
    logs: PathBuf,
    variables: Variables,
    enabled: watch::Sender<bool>,
    state: watch::Sender<Arc<DeviceServiceState>>,
    found: Mutex<Found>,
    /// One look at a time, so that an older one never replaces a newer one.
    looking: tokio::sync::Mutex<()>,
    /// More is known about a device.
    learned: Notify,
    screens: Screens,
}

struct Found {
    agents: bool,
    listed: bool,
    following: bool,
    sdk: Sdk,
    adb: Adb,
    problem: Option<DeviceError>,
    avds: Vec<Avd>,
    connected: Vec<Connected>,
    /// Emulators that start or stop.
    work: HashMap<String, Work>,
    /// Why emulators did not start the last time.
    failures: HashMap<String, DeviceError>,
    sessions: Vec<Session>,
}

struct Connected {
    listed: Listed,
    /// The virtual device of an emulator, as far as its files tell.
    avd: Option<String>,
    about: Option<About>,
    /// Asks the device about itself.
    _asking: JoinSet<()>,
}

/// What a device says about itself.
#[derive(Clone)]
struct About {
    emulator: bool,
    avd: Option<String>,
    name: Option<String>,
    version: Option<String>,
    booted: bool,
}

enum Work {
    Starting {
        serial: Option<String>,
        cancel: Arc<Notify>,
    },
    Stopping,
}

struct Session {
    of: DeviceSession,
    /// The device as it was last seen, for when it is gone.
    device: DeviceSummary,
}

/// A device that can be used now.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub(crate) id: String,
    pub(crate) serial: String,
    pub(crate) kind: DeviceKind,
    pub(crate) adb: Adb,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> String {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let ms = since.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    });
    let time = DateTimeUtc::from_epoch_millis(ms).unwrap_or_default();
    match serde_json::to_value(time) {
        Ok(serde_json::Value::String(text)) => text,
        _ => String::new(),
    }
}

impl Connected {
    fn is_emulator(&self) -> bool {
        self.listed.serial.starts_with("emulator-")
            || self.about.as_ref().is_some_and(|about| about.emulator)
    }

    fn id(&self) -> &str {
        self.avd
            .as_deref()
            .or_else(|| self.about.as_ref()?.avd.as_deref())
            .unwrap_or(&self.listed.serial)
    }

    fn state(&self) -> DeviceState {
        let booted = |about: &About| about.booted;
        match self.listed.state.as_str() {
            "device" => match &self.about {
                Some(about) if !about.booted => DeviceState::Starting,
                None if self.is_emulator() => DeviceState::Starting,
                _ => DeviceState::Ready,
            },
            // As long as it starts, adb reaches nobody in it.
            "offline" if self.is_emulator() && !self.about.as_ref().is_some_and(booted) => {
                DeviceState::Starting
            }
            "authorizing" | "connecting" => DeviceState::Starting,
            "unauthorized" => DeviceState::Unauthorized,
            "no permissions" => DeviceState::NoPermission,
            _ => DeviceState::Offline,
        }
    }

    fn summary(&self) -> DeviceSummary {
        let about = self.about.as_ref();
        let kind = if self.is_emulator() {
            DeviceKind::Emulator
        } else {
            DeviceKind::Phone
        };
        DeviceSummary {
            id: self.id().to_owned(),
            kind,
            name: about
                .and_then(|about| about.name.clone())
                .or_else(|| self.listed.model.clone())
                .unwrap_or_else(|| self.id().to_owned()),
            version: about.and_then(|about| about.version.clone()),
            state: self.state(),
            serial: Some(self.listed.serial.clone()),
            problem: None,
        }
    }
}

impl Found {
    fn devices(&self) -> Vec<DeviceSummary> {
        let mut devices: Vec<DeviceSummary> = self
            .avds
            .iter()
            .map(|avd| DeviceSummary {
                id: avd.id.clone(),
                kind: DeviceKind::Emulator,
                name: avd.name.clone(),
                version: avd.version.clone(),
                state: DeviceState::Stopped,
                serial: None,
                problem: None,
            })
            .collect();
        for connected in &self.connected {
            let summary = connected.summary();
            match devices.iter_mut().find(|device| device.id == summary.id) {
                Some(device) => {
                    device.state = summary.state;
                    device.serial = summary.serial;
                }
                None => devices.push(summary),
            }
        }
        for session in &self.sessions {
            if !devices.iter().any(|device| device.id == session.device.id) {
                devices.push(DeviceSummary {
                    state: DeviceState::Offline,
                    serial: None,
                    ..session.device.clone()
                });
            }
        }
        for device in &mut devices {
            match self.work.get(&device.id) {
                Some(Work::Starting { .. }) if device.state != DeviceState::Ready => {
                    device.state = DeviceState::Starting;
                }
                Some(Work::Stopping) => device.state = DeviceState::Stopping,
                _ => {}
            }
            if device.state == DeviceState::Stopped {
                device.problem = self.failures.get(&device.id).cloned();
            }
        }
        devices
    }

    fn device(&self, name: &str) -> Option<DeviceSummary> {
        self.devices()
            .into_iter()
            .find(|device| device.id == name || device.serial.as_deref() == Some(name))
    }

    /// A device that is not known by its files yet, but was started here.
    fn started(&self, serial: &str) -> Option<String> {
        self.work.iter().find_map(|(id, work)| match work {
            Work::Starting {
                serial: Some(started),
                ..
            } if started == serial => Some(id.clone()),
            _ => None,
        })
    }
}

/// Why a device cannot be used now.
fn why_not(device: &DeviceSummary) -> DeviceError {
    let name = &device.name;
    if let Some(problem) = &device.problem {
        return problem.clone();
    }
    let message = match device.state {
        DeviceState::Ready => format!("{name} does not answer."),
        DeviceState::Stopped => format!("{name} is off."),
        DeviceState::Starting => format!("{name} is starting."),
        DeviceState::Stopping => format!("{name} is turning off."),
        DeviceState::Unauthorized => format!(
            "{name} has not allowed this computer yet. Unlock it and confirm \"Allow USB debugging\"."
        ),
        DeviceState::Offline => {
            format!("{name} is not connected. Check its cable and that USB debugging is on.")
        }
        DeviceState::NoPermission => format!(
            "This computer does not let you use {name}. Add yourself to the group plugdev and install your distribution's Android udev rules, then connect it again."
        ),
    };
    problem(Reason::NotReady, message)
}

impl Devices {
    /// Reads and starts nothing before it is asked.
    #[must_use]
    pub fn new(options: DevicesOptions) -> Self {
        let adb = Adb::new(None, None);
        Self(Arc::new(Inner {
            logs: options.logs,
            variables: options.variables,
            enabled: watch::Sender::new(false),
            state: watch::Sender::default(),
            found: Mutex::new(Found {
                agents: false,
                listed: false,
                following: false,
                sdk: Sdk::default(),
                adb,
                problem: None,
                avds: Vec::new(),
                connected: Vec::new(),
                work: HashMap::new(),
                failures: HashMap::new(),
                sessions: Vec::new(),
            }),
            looking: tokio::sync::Mutex::new(()),
            learned: Notify::new(),
            screens: Screens::default(),
        }))
    }

    /// Takes over the settings. Switched off, nothing of the devices stays, but emulators run on.
    pub fn configure(&self, enabled: bool, agents: bool) {
        self.change(|found| {
            found.agents = agents;
            if !enabled {
                found.listed = false;
                found.problem = None;
                found.avds.clear();
                found.connected.clear();
                found.failures.clear();
                found.sessions.clear();
            }
            self.0.enabled.send_if_modified(|was| {
                let changed = *was != enabled;
                *was = enabled;
                changed
            });
        });
    }

    /// The state now and after each change. While somebody holds it, the devices of a list that
    /// was asked for once are followed.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Arc<DeviceServiceState>> {
        self.0.state.subscribe()
    }

    /// The same for who waits for a change: nobody else may be there to have the devices followed.
    pub(crate) fn followed(&self) -> watch::Receiver<Arc<DeviceServiceState>> {
        let states = self.subscribe();
        self.follow();
        states
    }

    #[must_use]
    pub fn agents_allowed(&self) -> bool {
        let state = self.0.state.borrow();
        state.enabled && state.agent_access_enabled
    }

    fn change<T>(&self, change: impl FnOnce(&mut Found) -> T) -> T {
        let mut found = lock(&self.0.found);
        let result = change(&mut found);
        let devices = found.devices();
        for session in &mut found.sessions {
            let seen = devices
                .iter()
                .find(|device| device.id == session.device.id && device.serial.is_some());
            if let Some(device) = seen {
                session.device = device.clone();
            }
        }
        self.0.state.send_if_modified(|state| {
            let next = DeviceServiceState {
                revision: state.revision,
                enabled: *self.0.enabled.borrow(),
                agent_access_enabled: found.agents,
                tools: found.sdk.tools(),
                listed: found.listed,
                problem: found.problem.clone(),
                devices,
                sessions: found
                    .sessions
                    .iter()
                    .map(|session| session.of.clone())
                    .collect(),
            };
            if next == **state {
                return false;
            }
            *state = Arc::new(DeviceServiceState {
                revision: next.revision + 1,
                ..next
            });
            true
        });
        result
    }

    fn allowed(&self) -> Result<(), DeviceError> {
        if *self.0.enabled.borrow() {
            return Ok(());
        }
        Err(problem(
            Reason::Off,
            "Devices are switched off. Turn on Use devices in Settings.",
        ))
    }

    /// Reads the SDK, the virtual devices and what is connected.
    pub async fn list(&self) -> Result<Arc<DeviceServiceState>, DeviceError> {
        self.allowed()?;
        self.look().await;
        self.follow();
        let known = async {
            loop {
                let mut learned = std::pin::pin!(self.0.learned.notified());
                learned.as_mut().enable();
                let asking = |found: &Found| {
                    let mut connected = found.connected.iter();
                    connected.any(|one| one.listed.state == "device" && one.about.is_none())
                };
                if !asking(&lock(&self.0.found)) {
                    return;
                }
                learned.await;
            }
        };
        // One that does not answer is listed without its version.
        let _ = tokio::time::timeout(LEARN_WITHIN, known).await;
        Ok(self.0.state.borrow().clone())
    }

    async fn look(&self) {
        let _one = self.0.looking.lock().await;
        let devices = self.clone();
        let read = tokio::task::spawn_blocking(move || {
            let variables = &devices.0.variables;
            let sdk = Sdk::find(variables);
            let avds = avd::folder(variables).map_or_else(Vec::new, |folder| avd::list(&folder));
            let port = variables("ANDROID_ADB_SERVER_PORT")
                .and_then(|port| port.to_str()?.trim().parse().ok());
            (Adb::new(sdk.adb.clone(), port), sdk, avds)
        });
        let Ok((adb, sdk, avds)) = read.await else {
            return;
        };
        self.change(|found| {
            found.adb = adb.clone();
            found.sdk = sdk;
            found.avds = avds;
        });
        let connected = async { adb.track().await?.next().await };
        self.connected(connected.await).await;
    }

    /// Takes over what adb lists. Callers hold `looking`.
    async fn connected(&self, listed: Result<Vec<Listed>, AdbError>) {
        let devices = self.clone();
        let serials: Vec<String> = listed
            .iter()
            .flatten()
            .map(|device| device.serial.clone())
            .collect();
        let avds = tokio::task::spawn_blocking(move || {
            let folder = emulator::running_folder(&devices.0.variables)?;
            let of = |serial: &String| {
                let avd = emulator::avd(&folder, emulator::console_port(serial)?)?;
                Some((serial.clone(), avd))
            };
            Some(serials.iter().filter_map(of).collect::<HashMap<_, _>>())
        });
        let mut avds = avds.await.ok().flatten().unwrap_or_default();
        if !*self.0.enabled.borrow() {
            return;
        }
        self.change(|found| {
            found.listed = true;
            found.problem = listed.as_ref().err().map(|error| found.trouble(error));
            let mut before = std::mem::take(&mut found.connected);
            for listed in listed.unwrap_or_default() {
                let known = before
                    .iter()
                    .position(|one| {
                        one.listed.serial == listed.serial
                            && one.listed.transport == listed.transport
                    })
                    .map(|at| before.swap_remove(at));
                let mut one = match known {
                    Some(known) => Connected { listed, ..known },
                    None => Connected {
                        listed,
                        avd: None,
                        about: None,
                        _asking: JoinSet::new(),
                    },
                };
                one.avd = avds
                    .remove(&one.listed.serial)
                    .or(one.avd)
                    .or_else(|| found.started(&one.listed.serial));
                if one.listed.state == "device" && one.about.is_none() && one._asking.is_empty() {
                    let about = learn(
                        Arc::downgrade(&self.0),
                        found.adb.clone(),
                        one.listed.serial.clone(),
                    );
                    one._asking.spawn(about);
                }
                found.connected.push(one);
            }
        });
    }

    /// Goes on reading what adb lists while anybody wants to know.
    fn follow(&self) {
        let mut found = lock(&self.0.found);
        if !std::mem::replace(&mut found.following, true) {
            tokio::spawn(self.clone().following());
        }
    }

    async fn following(self) {
        let mut wait = Duration::ZERO;
        loop {
            let nobody = async {
                let mut enabled = self.0.enabled.subscribe();
                tokio::select! {
                    () = self.0.state.closed() => {}
                    _ = enabled.wait_for(|enabled| !enabled) => {}
                }
            };
            tokio::select! {
                () = nobody => {
                    let mut found = lock(&self.0.found);
                    if self.0.state.is_closed() || !*self.0.enabled.borrow() {
                        found.following = false;
                        return;
                    }
                }
                (began, error) = async {
                    tokio::time::sleep(wait).await;
                    self.track().await
                } => {
                    tracing::debug!(%error, "the devices are not followed");
                    if matches!(error, AdbError::Missing) {
                        lock(&self.0.found).following = false;
                        return;
                    }
                    wait = if began {
                        Duration::ZERO
                    } else {
                        (wait * 2).clamp(Duration::from_secs(1), SLOWEST_RETRY)
                    };
                }
            }
        }
    }

    /// Follows until the adb server ends. Tells whether it had begun.
    async fn track(&self) -> (bool, AdbError) {
        let adb = lock(&self.0.found).adb.clone();
        let mut track = match adb.track().await {
            Ok(track) => track,
            Err(error) => {
                let text = error.to_string();
                let _one = self.0.looking.lock().await;
                self.connected(Err(error)).await;
                return (false, AdbError::Refused(text));
            }
        };
        let mut began = false;
        loop {
            match track.next().await {
                Ok(listed) => {
                    began = true;
                    let _one = self.0.looking.lock().await;
                    self.connected(Ok(listed)).await;
                }
                Err(error) => return (began, error),
            }
        }
    }

    /// The device by its id or its serial number, after a look when it is not known.
    async fn find(&self, name: &str) -> Result<DeviceSummary, DeviceError> {
        self.allowed()?;
        let known = lock(&self.0.found).device(name);
        if let Some(device) = known {
            return Ok(device);
        }
        self.list().await?;
        let known = lock(&self.0.found).device(name);
        known.ok_or_else(|| not_found(name))
    }

    /// Shows a device in a chat and starts it when it is off.
    pub async fn open(
        &self,
        thread_id: ThreadId,
        device: &str,
        by_agent: bool,
    ) -> Result<DeviceSession, DeviceError> {
        let device = self.find(device).await?;
        self.follow();
        if device.state == DeviceState::Stopped {
            self.start(&device.id)?;
        }
        Ok(self.change(|found| {
            let known = found
                .sessions
                .iter_mut()
                .find(|one| one.of.thread_id == thread_id && one.of.device_id == device.id);
            if let Some(session) = known {
                // The app shows what an agent opens; what the user has open stays the user's.
                if by_agent {
                    session.of.by_agent = true;
                    session.of.opened_at = now();
                }
                return session.of.clone();
            }
            let of = DeviceSession {
                thread_id,
                device_id: device.id.clone(),
                opened_at: now(),
                by_agent,
            };
            found.sessions.push(Session {
                of: of.clone(),
                device,
            });
            of
        }))
    }

    /// Takes a device out of a chat. It stays on.
    pub fn close(&self, thread_id: &ThreadId, device_id: &str) {
        self.change(|found| {
            found.sessions.retain(|session| {
                session.of.thread_id != *thread_id || session.of.device_id != device_id
            });
        });
    }

    /// The chat is gone and with it what it showed.
    pub fn chat_ended(&self, thread_id: &ThreadId) {
        self.change(|found| {
            found
                .sessions
                .retain(|session| session.of.thread_id != *thread_id);
        });
    }

    fn start(&self, id: &str) -> Result<(), DeviceError> {
        let cancel = Arc::new(Notify::new());
        let started = self.change(|found| {
            if found.work.contains_key(id) {
                return Ok(None);
            }
            if found.sdk.adb.is_none() {
                return Err(found.trouble(&AdbError::Missing));
            }
            let avd = found.avds.iter().find(|avd| avd.id == id).cloned();
            let avd = avd.ok_or_else(|| not_found(id))?;
            found.failures.remove(id);
            let work = Work::Starting {
                serial: None,
                cancel: Arc::clone(&cancel),
            };
            found.work.insert(id.to_owned(), work);
            Ok(Some(avd))
        })?;
        if let Some(avd) = started {
            let devices = self.clone();
            tokio::spawn(async move {
                let ended = devices.boot(&avd, &cancel).await;
                devices.change(|found| {
                    // Somebody may turn it off already.
                    if matches!(found.work.get(&avd.id), Some(Work::Starting { .. })) {
                        found.work.remove(&avd.id);
                    }
                    if let Err(error) = ended {
                        tracing::info!(
                            avd = avd.id,
                            error = error.message,
                            "an emulator did not start"
                        );
                        found.failures.insert(avd.id, error);
                    }
                });
            });
        }
        Ok(())
    }

    /// Starts an emulator and waits until it can be used.
    async fn boot(&self, avd: &Avd, cancel: &Notify) -> Result<(), DeviceError> {
        let mut states = self.followed();
        let (sdk, adb, taken) = {
            let found = lock(&self.0.found);
            let starting = found.work.values().filter_map(|work| match work {
                Work::Starting { serial, .. } => serial.as_deref(),
                Work::Stopping => None,
            });
            let serials = found.connected.iter().map(|one| one.listed.serial.as_str());
            let taken: Vec<u16> = serials
                .chain(starting)
                .filter_map(emulator::console_port)
                .collect();
            (found.sdk.clone(), found.adb.clone(), taken)
        };
        let mut started = Start {
            sdk: &sdk,
            avd: &avd.id,
            taken: &taken,
            logs: &self.0.logs,
            adb_port: adb.port(),
        }
        .run()?;
        self.change(|found| {
            if let Some(Work::Starting { serial, .. }) = found.work.get_mut(&avd.id) {
                *serial = Some(started.serial.clone());
            }
        });
        let ready = async {
            let ready = |state: &Arc<DeviceServiceState>| {
                let mut devices = state.devices.iter();
                devices.any(|one| one.id == avd.id && one.state == DeviceState::Ready)
            };
            states.wait_for(ready).await.is_ok()
        };
        let name = &avd.name;
        let error = tokio::select! {
            // First: who turned it off waits for it, also when it became ready meanwhile.
            biased;
            () = cancel.notified() => problem(
                Reason::NotReady,
                format!("{name} was turned off before it had started."),
            ),
            _ = ready => return Ok(()),
            _ = started.ended() => {
                return Err(started.failure(&format!("{name} did not start.")));
            }
            () = tokio::time::sleep(START_WITHIN) => {
                started.failure(&format!("{name} did not start within four minutes."))
            }
        };
        if let Err(error) = adb.console(&started.serial, &["kill"]).await {
            tracing::debug!(%error, "an emulator that did not start does not answer");
        }
        started.kill().await;
        Err(error)
    }

    /// Turns an emulator off for everybody.
    pub async fn shutdown(&self, device: &str) -> Result<(), DeviceError> {
        let device = self.find(device).await?;
        if device.kind != DeviceKind::Emulator {
            return Err(problem(
                Reason::Unsupported,
                format!(
                    "Only emulators can be turned off from here. {} is a phone.",
                    device.name
                ),
            ));
        }
        let mut states = self.followed();
        let console = self.change(|found| {
            found
                .sessions
                .retain(|session| session.of.device_id != device.id);
            let device = found.device(&device.id)?;
            match found.work.get(&device.id) {
                Some(Work::Starting { cancel, .. }) if device.state != DeviceState::Ready => {
                    cancel.notify_one();
                    None
                }
                Some(Work::Stopping) => None,
                _ => {
                    let serial = device.serial.clone()?;
                    found.work.insert(device.id.clone(), Work::Stopping);
                    Some((found.adb.clone(), serial))
                }
            }
        });
        let told = match &console {
            Some((adb, serial)) => adb.console(serial, &["kill"]).await.map(drop),
            None => Ok(()),
        };
        let off = states.wait_for(|state| {
            let mut devices = state.devices.iter();
            // While it stops, only its serial number tells whether it is still there.
            let on =
                |one: &DeviceSummary| one.serial.is_some() || one.state == DeviceState::Starting;
            !devices.any(|one| one.id == device.id && on(one))
        });
        let off = tokio::time::timeout(STOP_WITHIN, off).await.is_ok();
        if console.is_some() {
            self.change(|found| found.work.remove(&device.id));
        }
        match told {
            _ if off => Ok(()),
            Err(error) => Err(failed(&format!("turn off {}", device.name), &error)),
            Ok(()) => Err(problem(
                Reason::Failed,
                format!("{} did not turn off in time.", device.name),
            )),
        }
    }

    /// The device when it can be used now.
    pub(crate) async fn ready(&self, device: &str) -> Result<Target, DeviceError> {
        let device = self.find(device).await?;
        match (&device.serial, device.state) {
            (Some(serial), DeviceState::Ready) => Ok(Target {
                id: device.id.clone(),
                serial: serial.clone(),
                kind: device.kind,
                adb: lock(&self.0.found).adb.clone(),
            }),
            _ => Err(why_not(&device)),
        }
    }

    /// The device once it has started.
    pub(crate) async fn started_up(&self, device: &str) -> Result<Target, DeviceError> {
        let id = self.find(device).await?.id;
        let mut states = self.followed();
        let settled = |state: &Arc<DeviceServiceState>| {
            let mut devices = state.devices.iter();
            !devices.any(|one| one.id == id && one.state == DeviceState::Starting)
        };
        let waiting = tokio::time::timeout(START_WITHIN, states.wait_for(settled));
        // Its state says why when it still starts.
        drop(waiting.await);
        self.ready(&id).await
    }

    pub(crate) fn is_ready(&self, device: &str) -> bool {
        let device = lock(&self.0.found).device(device);
        device.is_some_and(|device| device.state == DeviceState::Ready)
    }

    /// Whether there is such a device, on or off.
    pub(crate) async fn known(&self, device: &str) -> Result<(), DeviceError> {
        self.find(device).await.map(drop)
    }

    /// Ends when a device is not listed any more.
    pub(crate) async fn lost(&self, device: &str) {
        let mut states = self.followed();
        let gone = |state: &Arc<DeviceServiceState>| {
            !state.enabled || state.listed && !state.devices.iter().any(|one| one.id == device)
        };
        if states.wait_for(gone).await.is_err() {
            std::future::pending::<()>().await;
        }
    }

    pub(crate) fn screen(&self, device: &str) -> Arc<Screen> {
        self.0.screens.of(self, device)
    }

    /// How an emulator is reached without a program on it.
    pub(crate) async fn endpoint(&self, target: &Target) -> Option<Endpoint> {
        let console = emulator::console_port(&target.serial)?;
        let devices = self.clone();
        let read = tokio::task::spawn_blocking(move || {
            let folder = emulator::running_folder(&devices.0.variables)?;
            emulator::endpoint(&folder, console)
        });
        read.await.ok()?
    }

    /// The device this chat opened last.
    pub(crate) fn opened(&self, thread_id: &ThreadId) -> Option<String> {
        let state = self.0.state.borrow();
        let sessions = state.sessions.iter();
        let session = sessions
            .filter(|session| session.thread_id == *thread_id)
            .max_by(|a, b| a.opened_at.cmp(&b.opened_at))?;
        Some(session.device_id.clone())
    }

    /// Serves the screen of a device to one viewer.
    pub async fn stream<S: AsyncRead + AsyncWrite + Send>(
        &self,
        open: Open,
        socket: WebSocket<S>,
        stopped: impl Future<Output = ()>,
    ) {
        screen::serve(self, open, socket, stopped).await;
    }
}

impl Found {
    /// Why nothing can be listed.
    fn trouble(&self, error: &AdbError) -> DeviceError {
        match (error, &self.sdk.root) {
            (AdbError::Missing, None) => problem(
                Reason::MissingTools,
                "Android SDK was not found. Install it with Android Studio or set ANDROID_HOME to your SDK directory.",
            ),
            (AdbError::Missing, Some(root)) => problem(
                Reason::MissingTools,
                format!(
                    "Android SDK Platform-Tools are missing from {}. Install them in Android Studio's SDK Manager.",
                    root.display()
                ),
            ),
            (error, _) => failed("read the devices", error),
        }
    }
}

const PROPERTIES: &str = "for name in ro.boot.qemu.avd_name ro.kernel.qemu.avd_name ro.boot.qemu ro.kernel.qemu \
    ro.product.manufacturer ro.product.model ro.build.version.release sys.boot_completed; \
    do getprop $name; done";
const UNTIL_BOOTED: &str = "while [ \"$(getprop sys.boot_completed)\" != 1 ]; do sleep 1; done";

/// Asks a device about itself, and again once it has started.
async fn learn(devices: Weak<Inner>, adb: Adb, serial: String) {
    let mut about = None;
    for _ in 0..LEARN_TIMES {
        match adb.text(&serial, PROPERTIES).await {
            Ok(text) => {
                about = Some(About::read(&text));
                break;
            }
            // It is listed a moment before it answers.
            Err(error) => tracing::debug!(%error, serial, "a device does not say what it is"),
        }
        tokio::time::sleep(LEARN_AGAIN).await;
    }
    let Some(mut about) = about else { return };
    let tell = |about: About| {
        let Some(devices) = devices.upgrade().map(Devices) else {
            return;
        };
        devices.change(|found| {
            let one = found
                .connected
                .iter_mut()
                .find(|one| one.listed.serial == serial);
            if let Some(one) = one {
                one.about = Some(about);
            }
        });
        devices.0.learned.notify_waiters();
    };
    tell(about.clone());
    if !about.booted {
        let booted = adb.run_within(&serial, UNTIL_BOOTED, START_WITHIN).await;
        if booted.is_ok_and(|output| output.code == 0) {
            about.booted = true;
            tell(about);
        }
    }
}

impl About {
    fn read(text: &str) -> Self {
        let mut lines = text.lines().map(str::trim);
        let mut next = || lines.next().filter(|line| !line.is_empty());
        let avd = [next(), next()].into_iter().flatten().next();
        let emulator = [next(), next()].contains(&Some("1"));
        let (maker, model, release, booted) = (next(), next(), next(), next());
        let name = model.map(|model| match maker {
            // Many begin with it already.
            Some(maker) if !model.to_lowercase().starts_with(&maker.to_lowercase()) => {
                let mut letters = maker.chars();
                let first = letters
                    .next()
                    .map(|letter| letter.to_uppercase().to_string());
                format!("{}{} {model}", first.unwrap_or_default(), letters.as_str())
            }
            _ => model.to_owned(),
        });
        Self {
            emulator: emulator || avd.is_some(),
            avd: avd.map(str::to_owned),
            name,
            version: release.map(|release| format!("Android {release}")),
            booted: booted == Some("1"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_says_what_it_is() {
        let phone = About::read("\n\n\n\nsamsung\nSM-S921B\n16\n1\n");
        assert_eq!(phone.name.as_deref(), Some("Samsung SM-S921B"));
        assert_eq!(phone.version.as_deref(), Some("Android 16"));
        assert!(phone.booted && !phone.emulator && phone.avd.is_none());
        let emulator = About::read("Pixel_9\n\n1\n\nGoogle\nGoogle Pixel\n15\n\n");
        assert_eq!(emulator.avd.as_deref(), Some("Pixel_9"));
        assert_eq!(emulator.name.as_deref(), Some("Google Pixel"));
        assert!(emulator.emulator && !emulator.booted);
    }
}
