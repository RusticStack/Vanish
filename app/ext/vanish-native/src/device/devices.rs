//! The devices of a server's computer, as the panel and the settings list them, and what they do
//! with them.

use std::cell::RefCell;
use std::rc::Rc;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    self, ClientServerSettingsPatch, DeviceAction, DeviceActionInput, DeviceAppearance,
    DeviceCloseInput, DeviceDetail, DeviceElements, DeviceError, DeviceOpenInput,
    DeviceOrientation, DevicePermission, DevicePermissionDecision, DeviceServiceState,
    DeviceSummary, DeviceTargetInput, DeviceTextSize, Empty, ThreadId, methods,
};
use vanish_client::device::{Opened, Sessions};
use vanish_client::{Client, Feed, FeedEvent, Pending, ServerKey};

use super::sample;
use crate::live::{self, Listeners, Listening};

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum DeviceKind {
    Emulator,
    Phone,
}

/// Where a device stands.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum DevicePhase {
    Stopped,
    Starting,
    Ready,
    Stopping,
    /// The phone was not told yet to trust the computer.
    Unauthorized,
    Offline,
    /// The computer's user may not use the phone's USB port.
    NoPermission,
}

/// What went wrong, in a sentence.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DeviceTrouble {
    pub message: String,
    /// What the emulator or adb said.
    pub details: Option<String>,
}

impl From<&DeviceError> for DeviceTrouble {
    fn from(error: &DeviceError) -> Self {
        Self {
            message: error.message.clone(),
            details: error.details.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Device {
    /// The same whether it runs or not.
    pub id: SharedString,
    pub kind: DeviceKind,
    pub name: SharedString,
    /// "Android 16"; null for a phone that does not let the computer in.
    pub version: Option<SharedString>,
    pub phase: DevicePhase,
    /// Why it did not start the last time.
    pub trouble: Option<DeviceTrouble>,
}

impl From<&DeviceSummary> for Device {
    fn from(device: &DeviceSummary) -> Self {
        use contracts::{DeviceKind as Kind, DeviceState as State};
        Self {
            id: device.id.clone().into(),
            kind: match device.kind {
                Kind::Emulator => DeviceKind::Emulator,
                Kind::Phone => DeviceKind::Phone,
            },
            name: device.name.clone().into(),
            version: device.version.clone().map(Into::into),
            phase: match device.state {
                State::Stopped => DevicePhase::Stopped,
                State::Starting => DevicePhase::Starting,
                State::Ready => DevicePhase::Ready,
                State::Stopping => DevicePhase::Stopping,
                State::Unauthorized => DevicePhase::Unauthorized,
                State::Offline => DevicePhase::Offline,
                State::NoPermission => DevicePhase::NoPermission,
            },
            trouble: device.problem.as_ref().map(Into::into),
        }
    }
}

/// What a chat can know about the devices.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct DeviceList {
    /// The server answered.
    pub ready: bool,
    /// Why it did not.
    pub error: Option<String>,
    /// The setting "Use devices" of the server.
    pub enabled: bool,
    /// Its setting "Agents can use devices".
    pub agents: bool,
    /// The devices were read once.
    pub listed: bool,
    /// The folder of the Android SDK; null when none was found.
    pub sdk: Option<String>,
    /// Its parts that are needed.
    pub adb: bool,
    pub emulator: bool,
    /// Why devices may be missing.
    pub trouble: Option<DeviceTrouble>,
    pub devices: Vec<Device>,
    /// The devices the chat shows, in the order they were opened.
    pub shown: Vec<SharedString>,
}

/// A device that came to the chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DeviceOpened {
    pub device: String,
    /// An agent opened it: the user has not seen it yet.
    pub by_agent: bool,
}

impl From<Opened> for DeviceOpened {
    fn from(opened: Opened) -> Self {
        Self {
            device: opened.device,
            by_agent: opened.by_agent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum DeviceTheme {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum DeviceText {
    Small,
    Default,
    Large,
    ExtraLarge,
}

#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum DeviceTurn {
    Portrait,
    LandscapeLeft,
    PortraitUpsideDown,
    LandscapeRight,
}

/// What an app may be allowed.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum DeviceRight {
    Camera,
    Microphone,
    Photos,
    Contacts,
    Calendar,
    Location,
    Notifications,
    Motion,
}

/// What a device said about itself a moment ago. What it does not tell is null.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct DeviceFacts {
    pub theme: Option<DeviceTheme>,
    pub text: Option<DeviceText>,
    pub reduce_motion: Option<bool>,
    pub network: Option<bool>,
    /// The package of the app in front.
    pub app: Option<String>,
}

impl From<DeviceDetail> for DeviceFacts {
    fn from(detail: DeviceDetail) -> Self {
        Self {
            theme: detail.appearance.map(|appearance| match appearance {
                DeviceAppearance::Light => DeviceTheme::Light,
                DeviceAppearance::Dark => DeviceTheme::Dark,
            }),
            text: detail.text_size.map(|size| match size {
                DeviceTextSize::Small => DeviceText::Small,
                DeviceTextSize::Default => DeviceText::Default,
                DeviceTextSize::Large => DeviceText::Large,
                DeviceTextSize::ExtraLarge => DeviceText::ExtraLarge,
            }),
            reduce_motion: detail.reduce_motion,
            network: detail.network,
            app: detail.foreground_app,
        }
    }
}

/// A place on the earth.
#[derive(Debug, Clone, Copy, PartialEq, JsObject)]
pub struct DevicePlace {
    pub latitude: f64,
    pub longitude: f64,
}

/// Allows an app something, or takes it away.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DeviceGrant {
    pub app: String,
    pub right: DeviceRight,
    pub allow: bool,
}

/// What is changed on a device; what is null stays.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct DeviceChange {
    pub theme: Option<DeviceTheme>,
    pub text: Option<DeviceText>,
    pub turn: Option<DeviceTurn>,
    pub reduce_motion: Option<bool>,
    pub network: Option<bool>,
    pub place: Option<DevicePlace>,
    pub grant: Option<DeviceGrant>,
    /// An address it opens, of the web or of an app.
    pub url: Option<String>,
    /// The package of an app to start.
    pub start: Option<String>,
    /// The package of an app to end.
    pub end: Option<String>,
}

impl From<DeviceChange> for Vec<DeviceAction> {
    fn from(change: DeviceChange) -> Self {
        let theme = change.theme.map(|theme| DeviceAction::SetAppearance {
            value: match theme {
                DeviceTheme::Light => DeviceAppearance::Light,
                DeviceTheme::Dark => DeviceAppearance::Dark,
            },
        });
        let text = change.text.map(|text| DeviceAction::SetTextSize {
            value: match text {
                DeviceText::Small => DeviceTextSize::Small,
                DeviceText::Default => DeviceTextSize::Default,
                DeviceText::Large => DeviceTextSize::Large,
                DeviceText::ExtraLarge => DeviceTextSize::ExtraLarge,
            },
        });
        let turn = change.turn.map(|turn| DeviceAction::SetOrientation {
            value: match turn {
                DeviceTurn::Portrait => DeviceOrientation::Portrait,
                DeviceTurn::LandscapeLeft => DeviceOrientation::LandscapeLeft,
                DeviceTurn::PortraitUpsideDown => DeviceOrientation::PortraitUpsideDown,
                DeviceTurn::LandscapeRight => DeviceOrientation::LandscapeRight,
            },
        });
        let still = change.reduce_motion;
        let place = change.place.map(|place| DeviceAction::SetLocation {
            latitude: place.latitude,
            longitude: place.longitude,
        });
        let grant = change.grant.map(|grant| DeviceAction::SetPermission {
            app: grant.app,
            permission: match grant.right {
                DeviceRight::Camera => DevicePermission::Camera,
                DeviceRight::Microphone => DevicePermission::Microphone,
                DeviceRight::Photos => DevicePermission::Photos,
                DeviceRight::Contacts => DevicePermission::Contacts,
                DeviceRight::Calendar => DevicePermission::Calendar,
                DeviceRight::Location => DevicePermission::Location,
                DeviceRight::Notifications => DevicePermission::Notifications,
                DeviceRight::Motion => DevicePermission::Motion,
            },
            decision: if grant.allow {
                DevicePermissionDecision::Grant
            } else {
                DevicePermissionDecision::Revoke
            },
        });
        [
            theme,
            text,
            turn,
            still.map(|value| DeviceAction::SetReduceMotion { value }),
            change
                .network
                .map(|value| DeviceAction::SetNetwork { value }),
            place,
            grant,
            change.url.map(|url| DeviceAction::OpenUrl { url }),
            change.end.map(|app| DeviceAction::TerminateApp { app }),
            change.start.map(|app| DeviceAction::LaunchApp { app }),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Something on a device's screen, as accessibility services see it. Its place counts from 0 to 1.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DevicePart {
    /// "Button".
    pub kind: String,
    pub label: Option<String>,
    /// Its resource name.
    pub id: Option<String>,
    /// "clickable", "checked" and the like.
    pub traits: Vec<String>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What is on a device's screen.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct DeviceParts {
    pub parts: Vec<DevicePart>,
    /// There were more.
    pub cut: bool,
}

impl From<DeviceElements> for DeviceParts {
    fn from(screen: DeviceElements) -> Self {
        let (across, down) = (
            f64::from(screen.width.max(1)),
            f64::from(screen.height.max(1)),
        );
        let part = |element: contracts::DeviceElement| {
            let [left, top, width, height] = element.bounds.map(f64::from);
            DevicePart {
                kind: element.kind,
                label: element.label,
                id: element.id,
                traits: element.traits,
                x: left / across,
                y: top / down,
                width: width / across,
                height: height / down,
            }
        };
        Self {
            parts: screen.elements.into_iter().map(part).collect(),
            cut: screen.cut,
        }
    }
}

struct Shared {
    server: ServerKey,
    thread: String,
    state: RefCell<Option<DeviceServiceState>>,
    sessions: RefCell<Sessions>,
    error: RefCell<Option<String>>,
    listeners: Listeners<Vec<DeviceOpened>>,
    following: RefCell<Option<Listening>>,
}

/// The devices of a server's computer, for a chat or, without one, for the settings. It follows
/// them once somebody listens; the server follows adb only for as long.
#[class]
pub struct Devices(Rc<Shared>);

#[class]
impl Devices {
    /// Without a chat: for the settings.
    pub fn new(server: String, thread: Option<String>) -> Self {
        let thread = thread.unwrap_or_default();
        Self(Rc::new(Shared {
            server: ServerKey::new(server),
            sessions: RefCell::new(Sessions::new(thread.clone())),
            thread,
            state: RefCell::default(),
            error: RefCell::default(),
            listeners: Listeners::default(),
            following: RefCell::default(),
        }))
    }

    /// The devices as they are now.
    pub fn now(&self) -> DeviceList {
        self.0.now()
    }

    /// Hears that something changed, and which devices came to the chat.
    pub fn on_change(&self, #[args(opened)] listener: Callback<Vec<DeviceOpened>>) -> Stop {
        self.0.follow();
        let id = self.0.listeners.add(listener);
        let shared = Rc::downgrade(&self.0);
        Stop::new(move || {
            if let Some(shared) = shared.upgrade() {
                shared.listeners.remove(id);
            }
        })
    }

    /// Looks again for the SDK, the emulators and the phones, also after an error.
    pub async fn refresh(this: Instance<Self>) -> Result<(), String> {
        let shared = this.with(|devices| devices.0.clone());
        if live::client().is_none() {
            // The invented settings do not reach here.
            sample::turn_on(sample::agents());
            return Ok(());
        }
        // The subscription ended with the error.
        if shared.error.take().is_some() && shared.following.take().is_some() {
            shared.follow();
        }
        let ask = |client: &Client| {
            client.call::<methods::DeviceList>(shared.server.clone(), &Empty::default())
        };
        let state = live::command(ask).await?;
        shared.take(state);
        Ok(())
    }

    /// Switches devices on for the server, and says whether its agents may use them.
    pub async fn turn_on(this: Instance<Self>, agents: bool) -> Result<(), String> {
        let shared = this.with(|devices| devices.0.clone());
        if live::client().is_none() {
            sample::turn_on(agents);
            return Ok(());
        }
        let patch = ClientServerSettingsPatch {
            enable_device_support: Some(true),
            enable_agent_device_access: Some(agents),
            ..ClientServerSettingsPatch::default()
        };
        crate::settings::save(shared.server.clone(), patch).await
    }

    /// Shows a device in the chat, and starts it if it is off. It answers at once; the list says
    /// how far it is.
    pub async fn open(this: Instance<Self>, device: String) -> Result<(), String> {
        let shared = this.with(|devices| devices.0.clone());
        if live::client().is_none() {
            sample::open(&shared.thread, &device);
            return Ok(());
        }
        let input = DeviceOpenInput {
            thread_id: shared.thread()?,
            device_id: device,
        };
        shared
            .command(|client, server| client.call::<methods::DeviceOpen>(server, &input))
            .await
            .map(|_| ())
    }

    /// Takes a device out of the chat. It stays on.
    pub async fn close(this: Instance<Self>, device: String) -> Result<(), String> {
        let shared = this.with(|devices| devices.0.clone());
        if live::client().is_none() {
            sample::close(&shared.thread, &device);
            return Ok(());
        }
        let input = DeviceCloseInput {
            thread_id: shared.thread()?,
            device_id: device,
        };
        shared
            .command(|client, server| client.call::<methods::DeviceClose>(server, &input))
            .await
    }

    /// Turns an emulator off, for every chat.
    pub async fn shut_down(this: Instance<Self>, device: String) -> Result<(), String> {
        let shared = this.with(|devices| devices.0.clone());
        if live::client().is_none() {
            sample::shut_down(&device);
            return Ok(());
        }
        let input = DeviceTargetInput { device_id: device };
        shared
            .command(|client, server| client.call::<methods::DeviceShutdown>(server, &input))
            .await
    }

    /// Asks a device for its settings and the app in front.
    pub async fn facts(this: Instance<Self>, device: String) -> Result<DeviceFacts, String> {
        let shared = this.with(|devices| devices.0.clone());
        if live::client().is_none() {
            return Ok(sample::facts());
        }
        let input = DeviceTargetInput { device_id: device };
        let detail = shared
            .command(|client, server| client.call::<methods::DeviceDetail>(server, &input))
            .await?;
        Ok(detail.into())
    }

    /// Changes something on a device, and tells how it is then.
    pub async fn change(
        this: Instance<Self>,
        device: String,
        change: DeviceChange,
    ) -> Result<DeviceFacts, String> {
        let shared = this.with(|devices| devices.0.clone());
        if live::client().is_none() {
            return Ok(sample::change(&shared.thread, &change));
        }
        let mut facts = DeviceFacts::default();
        for action in Vec::<DeviceAction>::from(change) {
            let input = DeviceActionInput {
                device_id: device.clone(),
                action,
            };
            let detail = shared
                .command(|client, server| client.call::<methods::DeviceAction>(server, &input))
                .await?;
            facts = detail.into();
        }
        Ok(facts)
    }

    /// What is on a device's screen.
    pub async fn parts(this: Instance<Self>, device: String) -> Result<DeviceParts, String> {
        let shared = this.with(|devices| devices.0.clone());
        if live::client().is_none() {
            return Ok(sample::parts());
        }
        let input = DeviceTargetInput { device_id: device };
        let screen = shared
            .command(|client, server| client.call::<methods::DeviceElements>(server, &input))
            .await?;
        Ok(screen.into())
    }

    /// A device's screen in full size, as PNG.
    pub async fn screenshot(this: Instance<Self>, device: String) -> Result<Vec<u8>, String> {
        let shared = this.with(|devices| devices.0.clone());
        if live::client().is_none() {
            return Ok(sample::screenshot());
        }
        shared
            .command(|client, server| client.device_screenshot(server, &device))
            .await
            .map(|png| png.to_vec())
    }
}

impl Shared {
    fn thread(&self) -> Result<ThreadId, String> {
        ThreadId::new(self.thread.as_str()).map_err(|error| error.to_string())
    }

    async fn command<T>(
        &self,
        ask: impl FnOnce(&Client, ServerKey) -> Pending<T>,
    ) -> Result<T, String> {
        let server = self.server.clone();
        live::command(|client| ask(client, server)).await
    }

    fn now(&self) -> DeviceList {
        let state = self.state.borrow();
        let error = self.error.borrow().clone();
        let Some(state) = state.as_ref() else {
            return DeviceList {
                error,
                ..DeviceList::default()
            };
        };
        let sessions = self.sessions.borrow();
        DeviceList {
            ready: true,
            error,
            enabled: state.enabled,
            agents: state.agent_access_enabled,
            listed: state.listed,
            sdk: state.tools.sdk.clone(),
            adb: state.tools.adb,
            emulator: state.tools.emulator,
            trouble: state.problem.as_ref().map(Into::into),
            devices: state.devices.iter().map(Into::into).collect(),
            shown: sessions
                .all()
                .map(|session| session.device_id.clone().into())
                .collect(),
        }
    }

    /// Takes a newer state and tells the listeners.
    fn take(&self, state: DeviceServiceState) {
        let known = self.state.borrow().as_ref().map(|held| held.revision);
        if known.is_some_and(|known| known > state.revision) {
            return;
        }
        let same = self.state.borrow().as_ref() == Some(&state);
        if same && self.error.take().is_none() {
            return;
        }
        self.error.replace(None);
        let opened = self.sessions.borrow_mut().take(&state);
        self.state.replace(Some(state));
        let opened: Vec<DeviceOpened> = opened.into_iter().map(Into::into).collect();
        self.listeners.post(&opened);
    }

    fn follow(self: &Rc<Self>) {
        if self.following.borrow().is_some() {
            return;
        }
        let me = Rc::downgrade(self);
        let Some(client) = live::client() else {
            sample::follow(move |state| {
                let Some(me) = me.upgrade() else {
                    return false;
                };
                me.take(state.clone());
                true
            });
            return;
        };
        let feed =
            client.watch::<methods::SubscribeDeviceState>(self.server.clone(), &Empty::default());
        let feed: RefCell<Feed<_>> = RefCell::new(feed);
        self.following.replace(Some(live::listen(move |_, changes| {
            let Some(me) = me.upgrade() else {
                return;
            };
            let mut feed = feed.borrow_mut();
            if !changes.feeds.contains(&feed.id) {
                return;
            }
            while let Some(event) = feed.try_next() {
                match event {
                    FeedEvent::Value(state) => me.take(state),
                    // A server that started anew counts from the beginning.
                    FeedEvent::Restarted => {
                        if let Some(state) = me.state.borrow_mut().as_mut() {
                            state.revision = 0;
                        }
                    }
                    FeedEvent::Failed(error) => {
                        me.error.replace(Some(error.to_string()));
                        me.listeners.post(&Vec::new());
                    }
                }
            }
        })));
    }
}
