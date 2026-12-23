//! Types of `packages/contracts/src/ipc.ts`.

use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::{Deserialize, Serialize};

string_enum! {
pub enum DesktopUpdateChannelSchema {
Latest = "latest",
Nightly = "nightly",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateStateSchema {
    pub enabled: bool,
    pub status: DesktopUpdateStatusSchema,
    pub channel: DesktopUpdateChannelSchema,
    pub current_version: String,
    pub host_arch: DesktopRuntimeArchSchema,
    pub app_arch: DesktopRuntimeArchSchema,
    pub running_under_arm64_translation: bool,
    #[serde(deserialize_with = "de::required")]
    pub available_version: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub downloaded_version: Option<String>,
    pub release_notes: Vec<DesktopUpdateReleaseNoteSchema>,
    #[serde(serialize_with = "json::numbers")]
    pub omitted_release_count: f64,
    #[serde(deserialize_with = "de::required", serialize_with = "json::numbers")]
    pub download_percent: Option<f64>,
    #[serde(deserialize_with = "de::required")]
    pub checked_at: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub message: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub error_context: Option<DesktopUpdateStateSchemaErrorContext>,
    pub can_retry: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub not_applied_version: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub channel_blocked_by_policy: Option<lit::True>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub track_mismatch: Option<DesktopUpdateStateSchemaTrackMismatch>,
}

string_enum! {
pub enum DesktopUpdateStatusSchema {
Disabled = "disabled",
Idle = "idle",
Checking = "checking",
UpToDate = "up-to-date",
Available = "available",
Manual = "manual",
Downloading = "downloading",
Downloaded = "downloaded",
Error = "error",
}
}

string_enum! {
pub enum DesktopRuntimeArchSchema {
Arm64 = "arm64",
X64 = "x64",
Other = "other",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateReleaseNoteSchema {
    pub version: String,
    pub items: Vec<String>,
    #[serde(serialize_with = "json::numbers")]
    pub total_items: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub released_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub intro: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub stats: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub footer: Option<String>,
}

string_enum! {
pub enum DesktopUpdateStateSchemaErrorContext {
Check = "check",
Download = "download",
Install = "install",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateStateSchemaTrackMismatch {
    pub build_channel: DesktopUpdateChannelSchema,
}
