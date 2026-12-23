//! Types of `packages/contracts/src/desktopBrowser.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

tagged_union! {
pub enum DesktopBrowserCommand: "type" {
Cdp(DesktopBrowserCommandCdp) = Some("cdp"),
Release(DesktopBrowserCommandRelease) = Some("release"),
Pointer(DesktopBrowserCommandPointer) = Some("pointer"),
ViewerSize(DesktopBrowserCommandViewerSize) = Some("viewerSize"),
Turn(DesktopBrowserCommandTurn) = Some("turn"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserCommandCdp {
    pub r#type: lit::Cdp,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserCommandRelease {
    pub r#type: lit::Release,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserCommandPointer {
    pub r#type: lit::Pointer,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
    pub phase: DesktopBrowserCommandPointerPhase,
    #[serde(serialize_with = "json::numbers")]
    pub x: f64,
    #[serde(serialize_with = "json::numbers")]
    pub y: f64,
}

string_enum! {
pub enum DesktopBrowserCommandPointerPhase {
Move = "move",
Click = "click",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserCommandViewerSize {
    pub r#type: lit::ViewerSize,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
    #[serde(deserialize_with = "de::required")]
    pub size: Option<DesktopBrowserCommandViewerSizeSize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserCommandViewerSizeSize {
    #[serde(deserialize_with = "de_i64")]
    pub width: i64,
    #[serde(deserialize_with = "de_i64")]
    pub height: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserCommandTurn {
    pub r#type: lit::Turn,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    pub active: bool,
}

tagged_union! {
pub enum DesktopBrowserEvent: "type" {
Attached(DesktopBrowserEventAttached) = Some("attached"),
Detached(DesktopBrowserEventDetached) = Some("detached"),
Cdp(DesktopBrowserEventCdp) = Some("cdp"),
LoadFailed(DesktopBrowserEventLoadFailed) = Some("loadFailed"),
Shown(DesktopBrowserEventShown) = Some("shown"),
Recording(DesktopBrowserEventRecording) = Some("recording"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserEventAttached {
    pub r#type: lit::Attached,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserEventDetached {
    pub r#type: lit::Detached,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserEventCdp {
    pub r#type: lit::Cdp,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserEventLoadFailed {
    pub r#type: lit::LoadFailed,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
    pub url: String,
    #[serde(deserialize_with = "de_i64")]
    pub code: i64,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserEventShown {
    pub r#type: lit::Shown,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
    pub shown: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBrowserEventRecording {
    pub r#type: lit::Recording,
    #[serde(deserialize_with = "de_string")]
    pub thread_id: String,
    #[serde(deserialize_with = "de_string")]
    pub tab_id: String,
    pub recording: bool,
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

fn check_i64(v: &mut i64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt])?;
    Ok(())
}

fn de_i64<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let mut value = <i64>::deserialize(d)?;
    check_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
