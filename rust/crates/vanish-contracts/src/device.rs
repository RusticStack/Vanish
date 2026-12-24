//! Android devices beside the chat: emulators and phones of the computer the server runs on.
//! Written by hand; the original describes hosts, iOS and helper programs that Vanish does not have.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

use crate::check::{self, Rule};
use crate::{Read, ThreadId, json, lit};

string_enum! {
pub enum DeviceKind {
Emulator = "emulator",
Phone = "phone",
}
}

string_enum! {
pub enum DeviceState {
Stopped = "stopped",
Starting = "starting",
Ready = "ready",
Stopping = "stopping",
Unauthorized = "unauthorized",
Offline = "offline",
NoPermission = "no-permission",
}
}

string_enum! {
pub enum DeviceAppearance {
Light = "light",
Dark = "dark",
}
}

string_enum! {
pub enum DeviceTextSize {
Small = "small",
Default = "default",
Large = "large",
ExtraLarge = "extra-large",
}
}

string_enum! {
pub enum DeviceOrientation {
Portrait = "portrait",
LandscapeLeft = "landscape_left",
PortraitUpsideDown = "portrait_upside_down",
LandscapeRight = "landscape_right",
}
}

string_enum! {
pub enum DevicePermission {
Camera = "camera",
Microphone = "microphone",
Photos = "photos",
Contacts = "contacts",
Calendar = "calendar",
Location = "location",
Notifications = "notifications",
Motion = "motion",
}
}

string_enum! {
pub enum DevicePermissionDecision {
Grant = "grant",
Revoke = "revoke",
}
}

string_enum! {
pub enum DeviceErrorReason {
Off = "off",
MissingTools = "missing-tools",
NotFound = "not-found",
NotReady = "not-ready",
DidNotStart = "did-not-start",
Unsupported = "unsupported",
Failed = "failed",
}
}

/// What went wrong, in words for the user and for agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceError {
    #[serde(rename = "_tag")]
    pub tag: lit::DeviceError,
    pub reason: DeviceErrorReason,
    pub message: String,
    /// What the emulator or adb said, for whoever wants to look closer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSummary {
    /// The name of an emulator's virtual device or the serial number of a phone: the same whether
    /// it runs or not.
    pub id: String,
    pub kind: DeviceKind,
    pub name: String,
    /// "Android 16"; unknown for a phone that does not let the computer in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub state: DeviceState,
    /// What adb calls it while it is connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// Why it did not start the last time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<DeviceError>,
}

/// What of the Android SDK is on the server's computer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceTools {
    /// Its folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdk: Option<String>,
    pub adb: bool,
    pub emulator: bool,
}

/// A device that a chat shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSession {
    pub thread_id: ThreadId,
    pub device_id: String,
    pub opened_at: String,
    /// The chat's agent opened it, last or alone.
    pub by_agent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceServiceState {
    /// Grows with each change.
    pub revision: u64,
    pub enabled: bool,
    pub agent_access_enabled: bool,
    pub tools: DeviceTools,
    /// Whether the devices were read once.
    pub listed: bool,
    /// Why the list may miss devices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<DeviceError>,
    pub devices: Vec<DeviceSummary>,
    pub sessions: Vec<DeviceSession>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceOpenInput {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "id")]
    pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCloseInput {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "id")]
    pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceTargetInput {
    #[serde(deserialize_with = "id")]
    pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInput {
    #[serde(deserialize_with = "id")]
    pub device_id: String,
    pub action: DeviceAction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DeviceAction {
    SetAppearance {
        value: DeviceAppearance,
    },
    SetTextSize {
        value: DeviceTextSize,
    },
    SetOrientation {
        value: DeviceOrientation,
    },
    SetReduceMotion {
        value: bool,
    },
    SetNetwork {
        value: bool,
    },
    SetLocation {
        #[serde(deserialize_with = "latitude", serialize_with = "json::numbers")]
        latitude: f64,
        #[serde(deserialize_with = "longitude", serialize_with = "json::numbers")]
        longitude: f64,
    },
    SetPermission {
        #[serde(deserialize_with = "id")]
        app: String,
        permission: DevicePermission,
        decision: DevicePermissionDecision,
    },
    OpenUrl {
        #[serde(deserialize_with = "line")]
        url: String,
    },
    LaunchApp {
        #[serde(deserialize_with = "id")]
        app: String,
    },
    TerminateApp {
        #[serde(deserialize_with = "id")]
        app: String,
    },
}

/// What the device said a moment ago. A setting it does not tell is left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDetail {
    pub device_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<DeviceAppearance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size: Option<DeviceTextSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduce_motion: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<bool>,
    /// The package of the app in front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground_app: Option<String>,
}

/// An element of the screen, as accessibility services see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceElement {
    /// Its class without the package: "Button".
    pub kind: String,
    /// Its text or description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Its resource name without the package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// In pixels of the screen: left, top, width, height.
    pub bounds: [i32; 4],
    /// Set for each of: "clickable", "editable", "scrollable", "checked", "selected", "focused",
    /// "disabled", "password".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traits: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct DeviceElements {
    /// The size of the screen in pixels, as it is turned now.
    pub width: i32,
    pub height: i32,
    pub elements: Vec<DeviceElement>,
    /// There were more than are listed.
    pub cut: bool,
}

fn text<'de, D: Deserializer<'de>>(d: D, longest: usize) -> Result<String, D::Error> {
    let mut value = String::deserialize(d)?;
    check::text(
        &mut value,
        &[Rule::Trim, Rule::NonBlank, Rule::Max(longest)],
    )
    .map_err(D::Error::custom)?;
    Ok(value)
}

fn id<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    text(d, 256)
}

fn line<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    text(d, 4096)
}

fn degrees<'de, D: Deserializer<'de>>(d: D, most: f64) -> Result<f64, D::Error> {
    let value = f64::deserialize(d)?;
    check::num(value, &[Rule::Ge(-most), Rule::Le(most)]).map_err(D::Error::custom)?;
    Ok(value)
}

fn latitude<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    degrees(d, 90.0)
}

fn longitude<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    degrees(d, 180.0)
}
