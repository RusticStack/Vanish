//! Types of `packages/contracts/src/editor.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum EditorId {
Cursor = "cursor",
Trae = "trae",
Kiro = "kiro",
Vscode = "vscode",
VscodeInsiders = "vscode-insiders",
Vscodium = "vscodium",
Zed = "zed",
Antigravity = "antigravity",
Idea = "idea",
Aqua = "aqua",
Clion = "clion",
Datagrip = "datagrip",
Dataspell = "dataspell",
Goland = "goland",
Phpstorm = "phpstorm",
Pycharm = "pycharm",
Rider = "rider",
Rubymine = "rubymine",
Rustrover = "rustrover",
Webstorm = "webstorm",
FileManager = "file-manager",
Devin = "devin",
}
}

string_enum! {
pub enum EditorLaunchStyle {
DirectPath = "direct-path",
Goto = "goto",
LineColumn = "line-column",
}
}

string_enum! {
pub enum FileManagerRevealKind {
Finder = "finder",
FileExplorer = "file-explorer",
Files = "files",
}
}

string_enum! {
pub enum RemoteOpenTargetKind {
Tailscale = "tailscale",
Mdns = "mdns",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteOpenTarget {
    pub kind: RemoteOpenTargetKind,
    #[serde(deserialize_with = "de_string")]
    pub host: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub username: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLauncherBrowserSpawnError {
    #[serde(rename = "_tag")]
    pub tag: lit::ExternalLauncherBrowserSpawnError,
    pub command: String,
    pub args: Vec<String>,
    pub cause: Value,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLauncherCommandNotFoundError {
    #[serde(rename = "_tag")]
    pub tag: lit::ExternalLauncherCommandNotFoundError,
    pub editor: EditorId,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLauncherEditorSpawnError {
    #[serde(rename = "_tag")]
    pub tag: lit::ExternalLauncherEditorSpawnError,
    pub command: String,
    pub args: Vec<String>,
    pub cause: Value,
    pub editor: EditorId,
    pub target: String,
}

tagged_union! {
pub enum ExternalLauncherError: "_tag" {
ExternalLauncherUnknownEditorError(ExternalLauncherUnknownEditorError) = Some("ExternalLauncherUnknownEditorError"),
ExternalLauncherUnsupportedEditorError(ExternalLauncherUnsupportedEditorError) = Some("ExternalLauncherUnsupportedEditorError"),
ExternalLauncherCommandNotFoundError(ExternalLauncherCommandNotFoundError) = Some("ExternalLauncherCommandNotFoundError"),
ExternalLauncherUnsupportedTargetError(ExternalLauncherUnsupportedTargetError) = Some("ExternalLauncherUnsupportedTargetError"),
ExternalLauncherRevealTargetMissingError(ExternalLauncherRevealTargetMissingError) = Some("ExternalLauncherRevealTargetMissingError"),
ExternalLauncherNoDesktopSessionError(ExternalLauncherNoDesktopSessionError) = Some("ExternalLauncherNoDesktopSessionError"),
ExternalLauncherBrowserSpawnError(ExternalLauncherBrowserSpawnError) = Some("ExternalLauncherBrowserSpawnError"),
ExternalLauncherEditorSpawnError(ExternalLauncherEditorSpawnError) = Some("ExternalLauncherEditorSpawnError"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLauncherUnknownEditorError {
    #[serde(rename = "_tag")]
    pub tag: lit::ExternalLauncherUnknownEditorError,
    pub editor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLauncherUnsupportedEditorError {
    #[serde(rename = "_tag")]
    pub tag: lit::ExternalLauncherUnsupportedEditorError,
    pub editor: EditorId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLauncherUnsupportedTargetError {
    #[serde(rename = "_tag")]
    pub tag: lit::ExternalLauncherUnsupportedTargetError,
    pub editor: EditorId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLauncherRevealTargetMissingError {
    #[serde(rename = "_tag")]
    pub tag: lit::ExternalLauncherRevealTargetMissingError,
    pub editor: EditorId,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLauncherNoDesktopSessionError {
    #[serde(rename = "_tag")]
    pub tag: lit::ExternalLauncherNoDesktopSessionError,
    pub editor: EditorId,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchEditorInput {
    #[serde(deserialize_with = "de_string_2")]
    pub cwd: String,
    pub editor: EditorId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<LaunchEditorInputPosition>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub project_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchEditorInputPosition {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub line: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub column: Option<u64>,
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

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
