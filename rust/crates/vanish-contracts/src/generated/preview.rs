//! Types of `packages/contracts/src/preview.ts`.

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
pub enum PreviewAppearancePreference {
System = "system",
Light = "light",
Dark = "dark",
}
}

string_enum! {
pub enum PreviewRuntime {
Desktop = "desktop",
Server = "server",
}
}

string_enum! {
pub enum PreviewViewportPresetId {
IphoneSe = "iphone-se",
IphoneXr = "iphone-xr",
Iphone12Pro = "iphone-12-pro",
Iphone14ProMax = "iphone-14-pro-max",
Pixel7 = "pixel-7",
SamsungGalaxyS8Plus = "samsung-galaxy-s8-plus",
SamsungGalaxyS20Ultra = "samsung-galaxy-s20-ultra",
IpadMini = "ipad-mini",
IpadAir = "ipad-air",
IpadPro = "ipad-pro",
SurfacePro7 = "surface-pro-7",
SurfaceDuo = "surface-duo",
GalaxyZFold5 = "galaxy-z-fold-5",
AsusZenbookFold = "asus-zenbook-fold",
SamsungGalaxyA5171 = "samsung-galaxy-a51-71",
NestHub = "nest-hub",
NestHubMax = "nest-hub-max",
}
}

tagged_union! {
pub enum PreviewViewportSetting: "_tag" {
Fill(PreviewViewportSettingFill) = Some("fill"),
Freeform(PreviewViewportSettingFreeform) = Some("freeform"),
Preset(PreviewViewportSettingPreset) = Some("preset"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewViewportSettingFill {
    #[serde(rename = "_tag")]
    pub tag: lit::Fill,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewViewportSettingFreeform {
    #[serde(rename = "_tag")]
    pub tag: lit::Freeform,
    #[serde(deserialize_with = "de_u64")]
    pub width: u64,
    #[serde(deserialize_with = "de_u64")]
    pub height: u64,
}
checked!(
    PreviewViewportSettingFreeform,
    check_preview_viewport_setting_freeform
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewViewportSettingPreset {
    #[serde(rename = "_tag")]
    pub tag: lit::Preset,
    #[serde(deserialize_with = "de_u64")]
    pub width: u64,
    #[serde(deserialize_with = "de_u64")]
    pub height: u64,
    pub preset_id: PreviewViewportSettingPresetPresetId,
}
checked!(
    PreviewViewportSettingPreset,
    check_preview_viewport_setting_preset
);

string_enum! {
pub enum PreviewViewportSettingPresetPresetId {
IphoneSe = "iphone-se",
IphoneXr = "iphone-xr",
Iphone12Pro = "iphone-12-pro",
Iphone14ProMax = "iphone-14-pro-max",
Pixel7 = "pixel-7",
SamsungGalaxyS8Plus = "samsung-galaxy-s8-plus",
SamsungGalaxyS20Ultra = "samsung-galaxy-s20-ultra",
IpadMini = "ipad-mini",
IpadAir = "ipad-air",
IpadPro = "ipad-pro",
SurfacePro7 = "surface-pro-7",
SurfaceDuo = "surface-duo",
GalaxyZFold5 = "galaxy-z-fold-5",
AsusZenbookFold = "asus-zenbook-fold",
SamsungGalaxyA5171 = "samsung-galaxy-a51-71",
NestHub = "nest-hub",
NestHubMax = "nest-hub-max",
Desktop1920x1080 = "desktop-1920x1080",
Desktop1440x900 = "desktop-1440x900",
Laptop1366x768 = "laptop-1366x768",
Laptop1280x800 = "laptop-1280x800",
IpadPro11 = "ipad-pro-11",
Iphone15Pro = "iphone-15-pro",
Pixel8 = "pixel-8",
GalaxyS24 = "galaxy-s24",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredLocalServer {
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub port: u64,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
    #[serde(deserialize_with = "de_option_string")]
    pub process_name: Option<String>,
    #[serde(deserialize_with = "de_option_u64")]
    pub pid: Option<u64>,
    #[serde(deserialize_with = "de::required")]
    pub terminal: Option<DiscoveredLocalServerTerminal>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub agent: Option<Option<DiscoveredLocalServerAgent>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredLocalServerTerminal {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string")]
    pub terminal_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredLocalServerAgent {
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredLocalServerList {
    pub servers: Vec<DiscoveredLocalServer>,
    pub scanned_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_url_probing: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HtmlPreviewTheme {
    pub appearance: OrchestrationV2SearchThreadInputTheme,
    #[serde(deserialize_with = "de_index_map_string_string")]
    pub colors: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewAdjustInput {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_3")]
    pub tab_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_scheme: Option<PreviewAppearancePreference>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_f64",
        serialize_with = "json::numbers"
    )]
    pub zoom_factor: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hard_reload: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<PreviewAdjustInputClear>,
}

string_enum! {
pub enum PreviewAdjustInputClear {
Cookies = "cookies",
Cache = "cache",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewClearProfileError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewClearProfileError,
    pub profile_id: String,
    pub cause: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewClearProfileInput {
    #[serde(deserialize_with = "de_string_4")]
    pub profile_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewCloseInput {
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tab_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewControlRequiredError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewControlRequiredError,
    pub tab_id: String,
}

tagged_union! {
pub enum PreviewError: "_tag" {
PreviewSessionLookupError(PreviewSessionLookupError) = Some("PreviewSessionLookupError"),
PreviewInvalidUrlError(PreviewInvalidUrlError) = Some("PreviewInvalidUrlError"),
PreviewControlRequiredError(PreviewControlRequiredError) = Some("PreviewControlRequiredError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSessionLookupError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewSessionLookupError,
    pub thread_id: String,
    pub tab_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewInvalidUrlError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewInvalidUrlError,
    #[serde(serialize_with = "json::numbers")]
    pub input_length: f64,
    pub reason: PreviewInvalidUrlErrorReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    pub cause: Value,
}

string_enum! {
pub enum PreviewInvalidUrlErrorReason {
Empty = "empty",
Parse = "parse",
UnsupportedProtocol = "unsupported-protocol",
Unexpected = "unexpected",
}
}

tagged_union! {
pub enum PreviewEvent: "type" {
Opened(Box<PreviewEventOpened>) = Some("opened"),
Navigated(Box<PreviewEventNavigated>) = Some("navigated"),
Resized(Box<PreviewEventResized>) = Some("resized"),
Failed(Box<PreviewEventFailed>) = Some("failed"),
Closed(PreviewEventClosed) = Some("closed"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewEventOpened {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub tab_id: String,
    pub created_at: String,
    #[serde(deserialize_with = "de_string")]
    pub server_epoch: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub revision: u64,
    pub r#type: lit::Opened,
    pub snapshot: PreviewSessionSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSessionSnapshot {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub tab_id: String,
    pub nav_status: PreviewNavStatus,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<PreviewViewportSetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_scheme: Option<PreviewAppearancePreference>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_f64",
        serialize_with = "json::numbers"
    )]
    pub zoom_factor: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<PreviewRuntime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal_request: Option<PreviewSessionSnapshotRevealRequest>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub opener_tab_id: Option<String>,
    pub updated_at: String,
}

tagged_union! {
pub enum PreviewNavStatus: "_tag" {
Idle(PreviewNavStatusIdle) = Some("Idle"),
Loading(PreviewNavStatusLoading) = Some("Loading"),
Success(PreviewNavStatusSuccess) = Some("Success"),
LoadFailed(PreviewNavStatusLoadFailed) = Some("LoadFailed"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewNavStatusIdle {
    #[serde(rename = "_tag")]
    pub tag: lit::Idle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewNavStatusLoading {
    #[serde(rename = "_tag")]
    pub tag: lit::Loading,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
    #[serde(deserialize_with = "de_string_5")]
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewNavStatusSuccess {
    #[serde(rename = "_tag")]
    pub tag: lit::Success,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
    #[serde(deserialize_with = "de_string_5")]
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewNavStatusLoadFailed {
    #[serde(rename = "_tag")]
    pub tag: lit::LoadFailed2,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
    #[serde(deserialize_with = "de_string_5")]
    pub title: String,
    #[serde(deserialize_with = "de_i64")]
    pub code: i64,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<PreviewNavStatusLoadFailedDownload>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewNavStatusLoadFailedDownload {
    pub id: String,
    pub file_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewSessionSnapshotRevealRequest {
    pub id: String,
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewEventNavigated {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub tab_id: String,
    pub created_at: String,
    #[serde(deserialize_with = "de_string")]
    pub server_epoch: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub revision: u64,
    pub r#type: lit::Navigated,
    pub snapshot: PreviewSessionSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewEventResized {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub tab_id: String,
    pub created_at: String,
    #[serde(deserialize_with = "de_string")]
    pub server_epoch: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub revision: u64,
    pub r#type: lit::Resized,
    pub snapshot: PreviewSessionSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<PreviewEventResizedRequest>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewEventResizedRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hard_reload: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<PreviewAdjustInputClear>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewEventFailed {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub tab_id: String,
    pub created_at: String,
    #[serde(deserialize_with = "de_string")]
    pub server_epoch: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub revision: u64,
    pub r#type: lit::Failed2,
    #[serde(deserialize_with = "de_string_2")]
    pub url: String,
    #[serde(deserialize_with = "de_string_5")]
    pub title: String,
    #[serde(deserialize_with = "de_i64")]
    pub code: i64,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<PreviewNavStatusLoadFailedDownload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_go_back: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub can_go_forward: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewEventClosed {
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string_3")]
    pub tab_id: String,
    pub created_at: String,
    #[serde(deserialize_with = "de_string")]
    pub server_epoch: String,
    #[serde(deserialize_with = "de_u64_3")]
    pub revision: u64,
    pub r#type: lit::Closed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewListInput {
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewListResult {
    pub sessions: Vec<PreviewSessionSnapshot>,
    #[serde(deserialize_with = "de_string")]
    pub server_epoch: String,
    #[serde(deserialize_with = "de_u64_4")]
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewOpenInput {
    pub thread_id: ThreadId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<PreviewViewportSetting>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<PreviewRuntime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_scheme: Option<PreviewAppearancePreference>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_f64",
        serialize_with = "json::numbers"
    )]
    pub zoom_factor: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRenderedViewportSize {
    #[serde(deserialize_with = "de_u64_5")]
    pub width: u64,
    #[serde(deserialize_with = "de_u64_5")]
    pub height: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewReportProfilesInput {
    #[serde(deserialize_with = "de_vec_browser_profile")]
    pub profiles: Vec<BrowserProfile>,
    #[serde(deserialize_with = "de_string_4")]
    pub default_profile_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub recording_frame_rate: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewReportStatusInput {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_3")]
    pub tab_id: String,
    pub nav_status: PreviewNavStatus,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewResizeInput {
    pub thread_id: ThreadId,
    #[serde(deserialize_with = "de_string_3")]
    pub tab_id: String,
    pub viewport: PreviewViewportSetting,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewStopLocalServerError {
    #[serde(rename = "_tag")]
    pub tag: lit::PreviewStopLocalServerError,
    pub reason: PreviewStopLocalServerErrorReason,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

string_enum! {
pub enum PreviewStopLocalServerErrorReason {
NotFound = "not-found",
SharedGroup = "shared-group",
Unsupported = "unsupported",
SignalFailed = "signal-failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewStopLocalServerInput {
    #[serde(deserialize_with = "de_u64_3")]
    pub pid: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub port: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewStreamHostSetup {
    pub need: PreviewStreamHostSetupNeed,
    pub command: String,
}

string_enum! {
pub enum PreviewStreamHostSetupNeed {
Sandbox = "sandbox",
Libraries = "libraries",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct PreviewViewportSize {
    #[serde(deserialize_with = "de_u64")]
    pub width: u64,
    #[serde(deserialize_with = "de_u64")]
    pub height: u64,
}
checked!(PreviewViewportSize, check_preview_viewport_size);

pub type BrowserRecordingFrameRate = u64;

pub type ConfiguredLocalServerUrls = Vec<String>;

pub type HtmlPreviewColor = String;

pub type PreviewTabId = String;

pub type PreviewZoomFactor = f64;

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(240.0), Rule::Le(3840.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_viewport_setting_freeform(v: &PreviewViewportSettingFreeform) -> check::Checked {
    custom::viewport_area(v.width, v.height)?;
    Ok(())
}

fn check_preview_viewport_setting_preset(v: &PreviewViewportSettingPreset) -> check::Checked {
    custom::viewport_area(v.width, v.height)?;
    Ok(())
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Gt(0.0), Rule::Lt(65536.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(2048)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Gt(0.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_index_map_string_string(v: &mut IndexMap<String, String>) -> check::Checked {
    check::retain_keys(v, &[Rule::Pattern("^--[a-z0-9-]{1,40}$")]);
    for x0 in v.values_mut() {
        check::text(
            x0,
            &[
                Rule::Max(96),
                Rule::Pattern(
                    "(?i)^(?:#[0-9a-f]{3,8}|[a-z]+|(?:rgba?|hsla?|oklch|oklab|lch|lab|hwb|color)\\([a-z0-9.,%+ /-]+\\))$",
                ),
            ],
        )?;
    }
    custom::max_theme_colors(v.len())?;
    Ok(())
}

fn de_index_map_string_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, String>, D::Error> {
    let mut value = <IndexMap<String, String>>::deserialize(d)?;
    check_index_map_string_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_f64(v: &mut Option<f64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::num(
            *x0,
            &[Rule::OneOf(&[
                0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
                4.0, 5.0,
            ])],
        )?;
    }
    Ok(())
}

fn de_option_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let mut value = <Option<f64>>::deserialize(d)?;
    check_option_f64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(64),
            Rule::Pattern("^[^\\p{Cc}]+$"),
        ],
    )?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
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

fn check_u64_3(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    Ok(())
}

fn de_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(
            x0,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Max(64),
                Rule::Pattern("^[^\\p{Cc}]+$"),
            ],
        )?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(512)])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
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

fn check_u64_4(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(2048)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_5(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Gt(0.0)])?;
    Ok(())
}

fn de_u64_5<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_browser_profile(v: &mut [BrowserProfile]) -> check::Checked {
    check::max_items(v.len(), 24)?;
    Ok(())
}

fn de_vec_browser_profile<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<BrowserProfile>, D::Error> {
    let mut value = <Vec<BrowserProfile>>::deserialize(d)?;
    check_vec_browser_profile(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::OneOf(&[30.0, 60.0])])?;
    }
    Ok(())
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_preview_viewport_size(v: &PreviewViewportSize) -> check::Checked {
    custom::viewport_area(v.width, v.height)?;
    Ok(())
}
