//! Types of `packages/contracts/src/device.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum DeviceAppearance {
Light = "light",
Dark = "dark",
}
}

string_enum! {
pub enum DeviceColorFilter {
None = "none",
Grayscale = "grayscale",
RedGreen = "red-green",
GreenRed = "green-red",
BlueYellow = "blue-yellow",
}
}

string_enum! {
pub enum DeviceHostStatus {
Disabled = "disabled",
Idle = "idle",
Installing = "installing",
Starting = "starting",
Ready = "ready",
Failed = "failed",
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
Reminders = "reminders",
Location = "location",
Notifications = "notifications",
Motion = "motion",
MediaLibrary = "media-library",
Faceid = "faceid",
}
}

string_enum! {
pub enum DevicePlatform {
Ios = "ios",
Android = "android",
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshDeviceHostConfig {
    #[serde(default = "default_ssh_device_host_config_kind")]
    pub kind: lit::Ssh,
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    #[serde(deserialize_with = "de_string_3")]
    pub target: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub identity_file: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub port: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct EasDeviceHostConfig {
    pub kind: lit::Eas,
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub app_id: Option<String>,
    #[serde(default = "default_eas_device_host_config_access_token")]
    pub access_token: SettingsSecretValue,
    #[serde(
        default = "default_eas_device_host_config_max_session_minutes",
        deserialize_with = "de_u64"
    )]
    pub max_session_minutes: u64,
    #[serde(
        default = "default_eas_device_host_config_idle_minutes",
        deserialize_with = "de_u64_2"
    )]
    pub idle_minutes: u64,
    #[serde(
        default = "default_eas_device_host_config_max_concurrent_sessions",
        deserialize_with = "de_u64_3"
    )]
    pub max_concurrent_sessions: u64,
}
checked!(EasDeviceHostConfig, check_eas_device_host_config);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimlockDeviceHostConfig {
    pub kind: lit::Simlock,
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    #[serde(deserialize_with = "de_string_4")]
    pub gateway_url: String,
    #[serde(default = "default_eas_device_host_config_access_token")]
    pub agent_token: SettingsSecretValue,
    #[serde(
        default = "default_eas_device_host_config_max_concurrent_sessions",
        deserialize_with = "de_u64_3"
    )]
    pub max_leases: u64,
    #[serde(
        default = "default_simlock_device_host_config_max_lease_minutes",
        deserialize_with = "de_u64_4"
    )]
    pub max_lease_minutes: u64,
}

tagged_union! {
pub enum DeviceActionInput: "type" {
SetAppearance(DeviceActionInputSetAppearance) = Some("setAppearance"),
SetTextSize(DeviceActionInputSetTextSize) = Some("setTextSize"),
SetToggle(DeviceActionInputSetToggle) = Some("setToggle"),
SetLiquidGlass(DeviceActionInputSetLiquidGlass) = Some("setLiquidGlass"),
SetColorFilter(DeviceActionInputSetColorFilter) = Some("setColorFilter"),
SetOrientation(DeviceActionInputSetOrientation) = Some("setOrientation"),
SetLocation(DeviceActionInputSetLocation) = Some("setLocation"),
ClearLocation(DeviceActionInputClearLocation) = Some("clearLocation"),
SetPermission(DeviceActionInputSetPermission) = Some("setPermission"),
OpenUrl(DeviceActionInputOpenUrl) = Some("openUrl"),
LaunchApp(DeviceActionInputLaunchApp) = Some("launchApp"),
TerminateApp(DeviceActionInputTerminateApp) = Some("terminateApp"),
Shake(DeviceActionInputShake) = Some("shake"),
SendPush(DeviceActionInputSendPush) = Some("sendPush"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputSetAppearance {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::SetAppearance,
    pub value: DeviceAppearance,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputSetTextSize {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::SetTextSize,
    pub value: DeviceTextSize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputSetToggle {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::SetToggle,
    pub setting: DeviceActionInputSetToggleSetting,
    pub value: bool,
}

string_enum! {
pub enum DeviceActionInputSetToggleSetting {
ReduceMotion = "reduceMotion",
IncreaseContrast = "increaseContrast",
ReduceTransparency = "reduceTransparency",
ShowBorders = "showBorders",
VoiceOver = "voiceOver",
NetworkEnabled = "networkEnabled",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputSetLiquidGlass {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::SetLiquidGlass,
    pub value: DeviceActionInputSetLiquidGlassValue,
}

string_enum! {
pub enum DeviceActionInputSetLiquidGlassValue {
Clear = "clear",
Tinted = "tinted",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputSetColorFilter {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::SetColorFilter,
    pub value: DeviceColorFilter,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputSetOrientation {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::SetOrientation,
    pub value: DeviceOrientation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputSetLocation {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::SetLocation,
    #[serde(deserialize_with = "de_f64", serialize_with = "json::numbers")]
    pub latitude: f64,
    #[serde(deserialize_with = "de_f64_2", serialize_with = "json::numbers")]
    pub longitude: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputClearLocation {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::ClearLocation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputSetPermission {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::SetPermission,
    #[serde(deserialize_with = "de_string_2")]
    pub app_id: String,
    pub permission: DevicePermission,
    pub decision: DeviceActionInputSetPermissionDecision,
}

string_enum! {
pub enum DeviceActionInputSetPermissionDecision {
Grant = "grant",
Revoke = "revoke",
Reset = "reset",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputOpenUrl {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::OpenUrl,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputLaunchApp {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::LaunchApp,
    #[serde(deserialize_with = "de_string_2")]
    pub app_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputTerminateApp {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::TerminateApp,
    #[serde(deserialize_with = "de_string_2")]
    pub app_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputShake {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::Shake,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionInputSendPush {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub r#type: lit::SendPush,
    #[serde(deserialize_with = "de_string_2")]
    pub app_id: String,
    pub payload: DeviceActionInputSendPushPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DeviceActionInputSendPushPayload {
    Text(String),
    Member1(IndexMap<String, Value>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActionUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::DeviceActionUnavailableError,
    pub operation: String,
    pub platform: DevicePlatform,
    pub reason: DeviceActionUnavailableErrorReason,
}

string_enum! {
pub enum DeviceActionUnavailableErrorReason {
Unsupported = "unsupported",
HelperMissing = "helper_missing",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceBootError {
    #[serde(rename = "_tag")]
    pub tag: lit::DeviceBootError,
    #[serde(deserialize_with = "de_string_6")]
    pub host_id: String,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub reason: DeviceBootErrorReason,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub diagnostics: Option<String>,
    pub cause: Value,
}

string_enum! {
pub enum DeviceBootErrorReason {
DiskSpace = "disk_space",
Timeout = "timeout",
LaunchFailed = "launch_failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCloseInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutdown: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceConfigureInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_access_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onboarding_completed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDetail {
    #[serde(deserialize_with = "de_string_6")]
    pub host_id: String,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub settings: DeviceSettings,
    #[serde(deserialize_with = "de::required")]
    pub foreground_app: Option<DeviceForegroundApp>,
    pub read_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<DeviceAppearance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size: Option<DeviceTextSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduce_motion: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub increase_contrast: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduce_transparency: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_borders: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_over: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquid_glass: Option<DeviceActionInputSetLiquidGlassValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_filter: Option<DeviceColorFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub location: Option<Option<DeviceSettingsLocation>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSettingsLocation {
    #[serde(serialize_with = "json::numbers")]
    pub latitude: f64,
    #[serde(serialize_with = "json::numbers")]
    pub longitude: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceForegroundApp {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDetailInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceEasAccount {
    pub signed_in_as: String,
    pub credential_source: DeviceEasAccountCredentialSource,
    pub apps: Vec<DeviceEasAccountAppsItem>,
}

string_enum! {
pub enum DeviceEasAccountCredentialSource {
Settings = "settings",
Env = "env",
EasLogin = "eas-login",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceEasAccountAppsItem {
    pub id: String,
    pub full_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceEasAccountError {
    #[serde(rename = "_tag")]
    pub tag: lit::DeviceEasAccountError,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceEasAccountInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<SettingsSecretValue>,
}

tagged_union! {
pub enum DeviceError: "_tag" {
DeviceHostUnavailableError(DeviceHostUnavailableError) = Some("DeviceHostUnavailableError"),
DevicePlatformUnavailableError(DevicePlatformUnavailableError) = Some("DevicePlatformUnavailableError"),
DeviceNotFoundError(DeviceNotFoundError) = Some("DeviceNotFoundError"),
DeviceBootError(DeviceBootError) = Some("DeviceBootError"),
DeviceOperationError(DeviceOperationError) = Some("DeviceOperationError"),
DeviceActionUnavailableError(DeviceActionUnavailableError) = Some("DeviceActionUnavailableError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceHostUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::DeviceHostUnavailableError,
    #[serde(deserialize_with = "de_string_6")]
    pub host_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_label: Option<String>,
    pub reason: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePlatformUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::DevicePlatformUnavailableError,
    #[serde(deserialize_with = "de_string_6")]
    pub host_id: String,
    pub platform: DevicePlatform,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::DeviceNotFoundError,
    #[serde(deserialize_with = "de_string_6")]
    pub host_id: String,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceOperationError {
    #[serde(rename = "_tag")]
    pub tag: lit::DeviceOperationError,
    pub operation: String,
    pub reason: DeviceOperationErrorReason,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "json::numbers"
    )]
    pub exit_code: Option<f64>,
    pub cause: Value,
}

string_enum! {
pub enum DeviceOperationErrorReason {
CommandFailed = "command_failed",
RequestFailed = "request_failed",
InvalidPayload = "invalid_payload",
SettingsFailed = "settings_failed",
HubRejected = "hub_rejected",
PackageManagerMissing = "package_manager_missing",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceHostStatusesValue {
    pub status: DeviceHostStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android_discovery_incomplete: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incomplete_platforms: Option<Vec<DevicePlatform>>,
}

tagged_union! {
pub enum DeviceHostSummary: "kind" {
Local(Box<DeviceHostSummaryLocal>) = Some("local") | Some("ssh"),
Eas(Box<DeviceHostSummaryEas>) = Some("eas"),
Simlock(Box<DeviceHostSummarySimlock>) = Some("simlock"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceHostSummaryLocal {
    #[serde(deserialize_with = "de_string_6")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    pub platforms: Vec<DevicePlatformAvailability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<DeviceToolVersions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_inspection_error: Option<String>,
    pub hub_installed: bool,
    pub agent_device_installed: bool,
    pub kind: DeviceHostSummaryLocalKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePlatformAvailability {
    pub platform: DevicePlatform,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolVersions {
    pub hub: DeviceToolVersion,
    pub agent: DeviceToolVersion,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolVersion {
    pub required_version: String,
    pub installed_versions: Vec<String>,
    #[serde(deserialize_with = "de::required")]
    pub running_version: Option<String>,
}

string_enum! {
pub enum DeviceHostSummaryLocalKind {
Local = "local",
Ssh = "ssh",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceHostSummaryEas {
    #[serde(deserialize_with = "de_string_6")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    pub platforms: Vec<DevicePlatformAvailability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<DeviceToolVersions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_inspection_error: Option<String>,
    pub hub_installed: bool,
    pub agent_device_installed: bool,
    pub kind: lit::Eas,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceHostSummarySimlock {
    #[serde(deserialize_with = "de_string_6")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    pub platforms: Vec<DevicePlatformAvailability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<DeviceToolVersions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_inspection_error: Option<String>,
    pub hub_installed: bool,
    pub agent_device_installed: bool,
    pub kind: lit::Simlock,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceListInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_tool: Option<DeviceListInputUpdateTool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspect_only: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub retry_host_id: Option<String>,
}

string_enum! {
pub enum DeviceListInputUpdateTool {
Hub = "hub",
Agent = "agent",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceOpenInput {
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub platform: DevicePlatform,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct DeviceServiceState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_host_retry: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_tool_update: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_tool_inspection: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_eas_hosts: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_simlock_hosts: Option<bool>,
    pub host_status: DeviceHostStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_status_detail: Option<String>,
    #[serde(deserialize_with = "de_index_map_string_device_host_statuses_va")]
    pub host_statuses: IndexMap<String, DeviceHostStatusesValue>,
    pub devices: Vec<DeviceSummary>,
    pub sessions: Vec<DeviceSession>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub booting_devices: Option<Vec<DeviceServiceStateBootingDevicesItem>>,
    pub onboarding_completed: bool,
    pub agent_access_enabled: bool,
    pub hub_base_path: String,
    #[serde(deserialize_with = "de_i64")]
    pub revision: i64,
    pub hosts: Vec<DeviceHostSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSummary {
    #[serde(deserialize_with = "de_string_6")]
    pub host_id: String,
    #[serde(deserialize_with = "de_string_5")]
    pub id: String,
    pub platform: DevicePlatform,
    #[serde(deserialize_with = "de_string_2")]
    pub name: String,
    pub version: String,
    pub booted: bool,
    pub physical: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSession {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_6")]
    pub host_id: String,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub opened_as: Option<String>,
    pub platform: DevicePlatform,
    pub opened_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceServiceStateBootingDevicesItem {
    #[serde(deserialize_with = "de_string_6")]
    pub host_id: String,
    #[serde(deserialize_with = "de_string_5")]
    pub id: String,
    pub platform: DevicePlatform,
    #[serde(deserialize_with = "de_string_2")]
    pub name: String,
    pub version: String,
    pub booted: bool,
    pub physical: bool,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceShutdownInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
    pub platform: DevicePlatform,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSimlockIdentity {
    pub gateway_url: String,
    pub signed_in_as: String,
    pub token_source: DeviceSimlockIdentityTokenSource,
}

string_enum! {
pub enum DeviceSimlockIdentityTokenSource {
Entered = "entered",
Settings = "settings",
Env = "env",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSimlockIdentityError {
    #[serde(rename = "_tag")]
    pub tag: lit::DeviceSimlockIdentityError,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSimlockIdentityInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub gateway_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_token: Option<SettingsSecretValue>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolCloseInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub device_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shutdown: Option<bool>,
}

tagged_union! {
pub enum DeviceToolError: "_tag" {
DeviceToolUnavailableError(DeviceToolUnavailableError) = Some("DeviceToolUnavailableError"),
DeviceHostUnavailableError(DeviceHostUnavailableError) = Some("DeviceHostUnavailableError"),
DevicePlatformUnavailableError(DevicePlatformUnavailableError) = Some("DevicePlatformUnavailableError"),
DeviceNotFoundError(DeviceNotFoundError) = Some("DeviceNotFoundError"),
DeviceBootError(DeviceBootError) = Some("DeviceBootError"),
DeviceOperationError(DeviceOperationError) = Some("DeviceOperationError"),
DeviceActionUnavailableError(DeviceActionUnavailableError) = Some("DeviceActionUnavailableError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolUnavailableError {
    #[serde(rename = "_tag")]
    pub tag: lit::DeviceToolUnavailableError,
    pub reason: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolListResult {
    #[serde(deserialize_with = "de_index_map_string_device_host_statuses_va")]
    pub host_statuses: IndexMap<String, DeviceHostStatusesValue>,
    pub hosts: Vec<DeviceHostSummary>,
    pub devices: Vec<DeviceSummary>,
    pub open: Vec<DeviceToolListResultOpenItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolListResultOpenItem {
    #[serde(deserialize_with = "de_string_6")]
    pub host_id: String,
    #[serde(deserialize_with = "de_string_5")]
    pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolOpenInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<DevicePlatform>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolOpenResult {
    pub device: DeviceSummary,
    pub agent_device: DeviceToolOpenResultAgentDevice,
    pub quick_start: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolOpenResultAgentDevice {
    pub command: String,
    pub target_args: Vec<String>,
    pub session: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolScreenshotResult {
    pub device: DeviceSummary,
    pub screenshot: DeviceToolScreenshotResultScreenshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolScreenshotResultScreenshot {
    pub mime_type: lit::ImagePng,
    pub data: String,
    #[serde(deserialize_with = "de_i64")]
    pub width: i64,
    #[serde(deserialize_with = "de_i64")]
    pub height: i64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceToolTargetInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub device_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub host_id: Option<String>,
}

pub type DeviceHostId = String;

pub type DeviceHostStatuses = IndexMap<String, DeviceHostStatusesValue>;

pub type DeviceId = String;

pub type EasDeviceHostConfigs = Vec<EasDeviceHostConfig>;

pub type SimlockDeviceHostConfigs = Vec<SimlockDeviceHostConfig>;

pub type SshDeviceHostConfigs = Vec<SshDeviceHostConfig>;

fn default_ssh_device_host_config_kind() -> lit::Ssh {
    lit::Ssh
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(128),
            Rule::Pattern("^[a-zA-Z0-9][a-zA-Z0-9_-]*$"),
            Rule::Custom(custom::not_local_host),
        ],
    )?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Pattern(
                "^[^\\t\\n\\x0B\\x0C\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}-][^\\t\\n\\x0B\\x0C\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}]*$",
            ),
        ],
    )?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(65535.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_eas_device_host_config_access_token() -> SettingsSecretValue {
    SettingsSecretValue::Text(String::new())
}

fn default_eas_device_host_config_max_session_minutes() -> u64 {
    30
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(115.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_eas_device_host_config_idle_minutes() -> u64 {
    10
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(60.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_eas_device_host_config_max_concurrent_sessions() -> u64 {
    2
}

fn check_u64_3(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(20.0)])?;
    Ok(())
}

fn de_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_eas_device_host_config(v: &EasDeviceHostConfig) -> check::Checked {
    custom::idle_below_session(v.idle_minutes, v.max_session_minutes)?;
    Ok(())
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Pattern(
                "^https?://[^\\t\\n\\x0B\\x0C\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}/]+/?$",
            ),
        ],
    )?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_simlock_device_host_config_max_lease_minutes() -> u64 {
    60
}

fn check_u64_4(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(5.0), Rule::Le(240.0)])?;
    Ok(())
}

fn de_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_f64(v: &mut f64) -> check::Checked {
    check::num(*v, &[Rule::Ge(-90.0), Rule::Le(90.0)])?;
    Ok(())
}

fn de_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let mut value = <f64>::deserialize(d)?;
    check_f64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_f64_2(v: &mut f64) -> check::Checked {
    check::num(*v, &[Rule::Ge(-180.0), Rule::Le(180.0)])?;
    Ok(())
}

fn de_f64_2<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let mut value = <f64>::deserialize(d)?;
    check_f64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(2000)])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_index_map_string_device_host_statuses_va(
    v: &mut IndexMap<String, DeviceHostStatusesValue>,
) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_index_map_string_device_host_statuses_va<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, DeviceHostStatusesValue>, D::Error> {
    let mut value = <IndexMap<String, DeviceHostStatusesValue>>::deserialize(d)?;
    check_index_map_string_device_host_statuses_va(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_i64(v: &mut i64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt])?;
    Ok(())
}

fn de_i64<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let mut value = <i64>::deserialize(d)?;
    check_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim])?;
    }
    Ok(())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
