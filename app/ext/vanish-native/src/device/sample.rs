//! Devices that are not there, for the app with invented data. They are the same for every chat, and
//! do what they are told at once.

use std::cell::RefCell;
use std::sync::Arc;

use vanish_client::contracts::{
    DeviceError, DeviceErrorReason, DeviceKind, DeviceServiceState, DeviceSession, DeviceState,
    DeviceSummary, DeviceTools, ThreadId, lit,
};
use vanish_client::preview::Picture;

use super::devices::{DeviceChange, DeviceFacts, DevicePart, DeviceParts, DeviceText, DeviceTheme};
use super::view::{DeviceLink, DeviceScreenState};

const SCREEN: &[u8] = include_bytes!("sample.jpeg");
const NOW: &str = "2026-12-23T20:00:00.000Z";

type Hears = Box<dyn Fn(&DeviceServiceState) -> bool>;

thread_local! {
    static STATE: RefCell<DeviceServiceState> = RefCell::new(first());
    static FACTS: RefCell<DeviceFacts> = RefCell::new(DeviceFacts {
        theme: Some(DeviceTheme::Light),
        text: Some(DeviceText::Default),
        reduce_motion: Some(false),
        network: Some(true),
        app: Some("com.example.harbor".to_owned()),
    });
    static HEARS: RefCell<Vec<Hears>> = const { RefCell::new(Vec::new()) };
    static PICTURE: RefCell<Option<Arc<Picture>>> = const { RefCell::new(None) };
}

fn first() -> DeviceServiceState {
    let device = |id: &str, kind, name: &str, version: Option<&str>, state| DeviceSummary {
        id: id.to_owned(),
        kind,
        name: name.to_owned(),
        version: version.map(str::to_owned),
        state,
        serial: None,
        problem: None,
    };
    use DeviceKind::{Emulator, Phone};
    DeviceServiceState {
        revision: 1,
        enabled: false,
        agent_access_enabled: false,
        tools: DeviceTools {
            sdk: Some("/home/ada/Android/Sdk".to_owned()),
            adb: true,
            emulator: true,
        },
        listed: true,
        problem: None,
        devices: vec![
            device(
                "Pixel_9",
                Emulator,
                "Pixel 9",
                Some("Android 16"),
                DeviceState::Ready,
            ),
            device(
                "Tablet",
                Emulator,
                "Tablet",
                Some("Android 15"),
                DeviceState::Stopped,
            ),
            device(
                "R5CX10ABCDE",
                Phone,
                "Galaxy S24",
                Some("Android 16"),
                DeviceState::Ready,
            ),
            device(
                "2B031JEGR04",
                Phone,
                "2B031JEGR04",
                None,
                DeviceState::Unauthorized,
            ),
        ],
        sessions: Vec::new(),
    }
}

fn trouble(message: &str, details: Option<&str>) -> DeviceError {
    DeviceError {
        tag: lit::DeviceError,
        reason: DeviceErrorReason::Failed,
        message: message.to_owned(),
        details: details.map(str::to_owned),
    }
}

/// Tells the state now and after each change, for as long as `hears` says true.
pub fn follow(hears: impl Fn(&DeviceServiceState) -> bool + 'static) {
    if STATE.with_borrow(&hears) {
        HEARS.with_borrow_mut(|all| all.push(Box::new(hears)));
    }
}

fn edit(edit: impl FnOnce(&mut DeviceServiceState)) {
    let state = STATE.with_borrow_mut(|state| {
        edit(state);
        state.revision += 1;
        state.clone()
    });
    HEARS.with_borrow_mut(|all| all.retain(|hears| hears(&state)));
}

pub fn turn_on(agents: bool) {
    edit(|state| {
        state.enabled = true;
        state.agent_access_enabled = agents;
    });
}

pub fn agents() -> bool {
    STATE.with_borrow(|state| state.agent_access_enabled)
}

pub fn open(thread: &str, device: &str) {
    show(thread, device, false);
}

fn show(thread: &str, device: &str, by_agent: bool) {
    let Ok(thread_id) = ThreadId::new(thread) else {
        return;
    };
    edit(|state| {
        if let Some(found) = state.devices.iter_mut().find(|held| held.id == device)
            && found.state == DeviceState::Stopped
        {
            found.state = DeviceState::Ready;
        }
        let shown = |held: &DeviceSession| held.thread_id == thread_id && held.device_id == device;
        if !state.sessions.iter().any(shown) {
            state.sessions.push(DeviceSession {
                thread_id: thread_id.clone(),
                device_id: device.to_owned(),
                opened_at: NOW.to_owned(),
                by_agent,
            });
        }
    });
}

pub fn close(thread: &str, device: &str) {
    edit(|state| {
        state
            .sessions
            .retain(|held| held.thread_id.as_str() != thread || held.device_id != device);
    });
}

pub fn shut_down(device: &str) {
    edit(|state| {
        state.sessions.retain(|held| held.device_id != device);
        if let Some(found) = state.devices.iter_mut().find(|held| held.id == device) {
            found.state = DeviceState::Stopped;
        }
    });
}

pub fn facts() -> DeviceFacts {
    FACTS.with_borrow(Clone::clone)
}

/// Some addresses do something else: "agent" is an agent that opens a device, the others change
/// what there is.
pub fn change(thread: &str, change: &DeviceChange) -> DeviceFacts {
    match change.url.as_deref() {
        Some("agent") => show(thread, "Tablet", true),
        Some("none") => edit(|state| {
            state.devices.clear();
            state.sessions.clear();
        }),
        Some("bare") => edit(|state| {
            state.devices.clear();
            state.sessions.clear();
            state.tools = DeviceTools::default();
            state.problem = Some(trouble(
                "Android SDK was not found. Install it with Android Studio or set ANDROID_HOME to your SDK directory.",
                None,
            ));
        }),
        Some("broken") => edit(|state| {
            let details = Some("cannot connect to daemon");
            state.problem = Some(trouble("Could not read the devices.", details));
        }),
        _ => {}
    }
    FACTS.with_borrow_mut(|facts| {
        facts.theme = change.theme.or(facts.theme);
        facts.text = change.text.or(facts.text);
        facts.reduce_motion = change.reduce_motion.or(facts.reduce_motion);
        facts.network = change.network.or(facts.network);
        facts.app = change.start.clone().or(facts.app.take());
        facts.clone()
    })
}

pub fn parts() -> DeviceParts {
    let part = |kind: &str, label: &str, id: &str, y: f64, height: f64| DevicePart {
        kind: kind.to_owned(),
        label: Some(label.to_owned()),
        id: Some(id.to_owned()),
        traits: vec!["clickable".to_owned()],
        x: 0.05,
        y,
        width: 0.9,
        height,
    };
    DeviceParts {
        parts: vec![
            part("TextView", "Berth 1", "berth_1", 0.2, 0.1),
            part("TextView", "Berth 2", "berth_2", 0.32, 0.1),
            part("Button", "New arrival", "new_arrival", 0.85, 0.08),
        ],
        cut: false,
    }
}

/// The screen every device shows, but for one that is not on.
pub fn screen(device: &str) -> (DeviceScreenState, Option<Arc<Picture>>) {
    let on = STATE.with_borrow(|state| {
        let mut devices = state.devices.iter();
        devices.any(|held| held.id == device && held.state == DeviceState::Ready)
    });
    if !on {
        let state = DeviceScreenState {
            link: DeviceLink::Unavailable,
            message: Some("The device is off.".to_owned()),
            ..DeviceScreenState::default()
        };
        return (state, None);
    }
    let picture = PICTURE.with_borrow_mut(|held| {
        if held.is_none() {
            *held = Picture::read(SCREEN).map(Arc::new);
        }
        held.clone()
    });
    let state = DeviceScreenState {
        link: DeviceLink::Live,
        ..DeviceScreenState::default()
    };
    (state, picture)
}

pub fn screenshot() -> Vec<u8> {
    SCREEN.to_vec()
}
