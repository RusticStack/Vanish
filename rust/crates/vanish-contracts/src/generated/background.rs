//! Types of `packages/contracts/src/background.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum BackgroundBooleanState {
True = "true",
False = "false",
Unknown = "unknown",
}
}

string_enum! {
pub enum ClientKind {
Web = "web",
DesktopRenderer = "desktop-renderer",
Mobile = "mobile",
Unknown = "unknown",
}
}

string_enum! {
pub enum HostPowerSource {
Unknown = "unknown",
NodeMacosShell = "node-macos-shell",
NodeMacosNative = "node-macos-native",
NodeLinux = "node-linux",
NodeWindows = "node-windows",
ElectronMain = "electron-main",
}
}

string_enum! {
pub enum HostPowerThermalState {
Unknown = "unknown",
Nominal = "nominal",
Fair = "fair",
Serious = "serious",
Critical = "critical",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundPolicySnapshot {
    pub host_power: HostPowerSnapshot,
    pub leases: Vec<ClientActivityLease>,
    #[serde(serialize_with = "json::numbers")]
    pub active_foreground_lease_count: f64,
    pub active_scope_keys: Vec<String>,
    pub should_run_opportunistic_work: bool,
    pub updated_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostPowerSnapshot {
    pub source: HostPowerSource,
    pub idle: BackgroundBooleanState,
    #[serde(deserialize_with = "de::required", serialize_with = "json::numbers")]
    pub idle_seconds: Option<f64>,
    pub locked: BackgroundBooleanState,
    pub suspended: bool,
    pub on_battery: BackgroundBooleanState,
    pub low_power_mode: BackgroundBooleanState,
    pub thermal_state: HostPowerThermalState,
    pub stale: bool,
    pub updated_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientActivityLease {
    pub session_id: AuthSessionId,
    pub rpc_client_id: RpcClientId,
    #[serde(deserialize_with = "de_string")]
    pub client_id: String,
    pub client_kind: ClientKind,
    pub visible: bool,
    pub focused: bool,
    pub recently_interacted: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub app_state: Option<ClientActivityLeaseAppState>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub low_power_mode: Option<BackgroundBooleanState>,
    pub scopes: Vec<BackgroundScope>,
    pub updated_at: DateTimeUtc,
    pub expires_at: DateTimeUtc,
}

string_enum! {
pub enum ClientActivityLeaseAppState {
Active = "active",
Inactive = "inactive",
Background = "background",
Unknown = "unknown",
}
}

tagged_union! {
pub enum BackgroundScope: "type" {
ServerConfig(BackgroundScopeServerConfig) = Some("server-config"),
ProviderStatus(BackgroundScopeProviderStatus) = Some("provider-status"),
VcsStatus(BackgroundScopeVcsStatus) = Some("vcs-status"),
GitRefs(BackgroundScopeGitRefs) = Some("git-refs"),
Diagnostics(BackgroundScopeDiagnostics) = Some("diagnostics"),
Thread(BackgroundScopeThread) = Some("thread"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeServerConfig {
    pub r#type: lit::ServerConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeProviderStatus {
    pub r#type: lit::ProviderStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub instance_id: Option<ProviderInstanceId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeVcsStatus {
    pub r#type: lit::VcsStatus,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeGitRefs {
    pub r#type: lit::GitRefs,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeDiagnostics {
    pub r#type: lit::Diagnostics,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeThread {
    pub r#type: lit::Thread,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientActivityReportInput {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub environment_id: Option<EnvironmentId>,
    #[serde(deserialize_with = "de_string")]
    pub client_id: String,
    pub client_kind: ClientKind,
    pub visible: bool,
    pub focused: bool,
    pub recently_interacted: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub app_state: Option<ClientActivityLeaseAppState>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub low_power_mode: Option<BackgroundBooleanState>,
    pub scopes: Vec<BackgroundScope>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some",
        serialize_with = "json::numbers"
    )]
    pub ttl_ms: Option<f64>,
    pub observed_at: DateTimeUtc,
}

pub type ClientActivityClientId = String;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
