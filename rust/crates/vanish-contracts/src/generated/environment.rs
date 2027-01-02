use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum EnvironmentMachineKind {
Server = "server",
Cloud = "cloud",
Linux = "linux",
Desktop = "desktop",
Laptop = "laptop",
MacMini = "mac-mini",
MacStudio = "mac-studio",
}
}

string_enum! {
pub enum ExecutionEnvironmentPlatformArch {
Arm64 = "arm64",
X64 = "x64",
Other = "other",
}
}

string_enum! {
pub enum ExecutionEnvironmentPlatformOs {
Darwin = "darwin",
Linux = "linux",
Windows = "windows",
Unknown = "unknown",
}
}

string_enum! {
pub enum ThreadEnvMode {
Local = "local",
Worktree = "worktree",
}
}

string_enum! {
pub enum WorktreeSubmodules {
Recursive = "recursive",
TopLevel = "top-level",
None = "none",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionEnvironmentCapabilities {
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub repository_identity: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub ws_ack_window: Option<u64>,
    /// Reports live attachments and accepts a guarded release for one chat.
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "de_null_default_bool"
    )]
    pub agent_sessions: bool,
    /// Each message runs with the modes it was sent with.
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub message_modes: bool,
    /// A thread can sleep until one of its pull requests changes.
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "de_null_default_bool"
    )]
    pub pull_request_snooze: bool,
    /// A user can reserve a move for one specific turn.
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "de_null_default_bool"
    )]
    pub scheduled_handoff: bool,
    /// The move picker can show machines as they answer.
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "de_null_default_bool"
    )]
    pub handoff_progress: bool,
    /// The Git panel can compare two remotes and review LFS transfers.
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "de_null_default_bool"
    )]
    pub git_homes: bool,
    /// Saving a workflow checks the version the editor saw.
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "de_null_default_bool"
    )]
    pub workflow_file_checks: bool,
    /// `server.updateItself` works there.
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "de_null_default_bool"
    )]
    pub updates_itself: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionEnvironmentDescriptor {
    pub environment_id: EnvironmentId,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    pub platform: ExecutionEnvironmentPlatform,
    #[serde(deserialize_with = "de_string")]
    pub server_version: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64"
    )]
    pub orchestration_protocol_version: Option<i64>,
    pub capabilities: ExecutionEnvironmentCapabilities,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionEnvironmentPlatform {
    pub os: ExecutionEnvironmentPlatformOs,
    pub arch: ExecutionEnvironmentPlatformArch,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_environment_machine_kind"
    )]
    pub machine: Option<EnvironmentMachineKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryIdentity {
    #[serde(deserialize_with = "de_string")]
    pub canonical_key: String,
    pub locator: RepositoryIdentityLocator,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub web_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub root_path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub display_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider: Option<SourceControlProviderKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub owner: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub origin: Option<RepositoryOrigin>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryIdentityLocator {
    pub source: lit::GitRemote,
    #[serde(deserialize_with = "de_string_3")]
    pub remote_name: String,
    #[serde(deserialize_with = "de_string")]
    pub remote_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryOrigin {
    #[serde(deserialize_with = "de_string")]
    pub canonical_key: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub remote_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub display_name: Option<String>,
}

fn de_null_default_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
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

fn check_option_i64(v: &mut Option<i64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt])?;
    }
    Ok(())
}

fn de_option_i64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_lenient_option_environment_machine_kind<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<EnvironmentMachineKind>, D::Error> {
    de::lenient(d, |_| Ok(()))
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

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::TrimAscii, Rule::NonBlank])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
