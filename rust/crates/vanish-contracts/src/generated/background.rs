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
}
}

string_enum! {
pub enum HostPowerThermalState {
Unknown = "unknown",
Critical = "critical",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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
VcsStatus(BackgroundScopeVcsStatus) = Some("vcs-status"),
Diagnostics(BackgroundScopeDiagnostics) = Some("diagnostics"),
Thread(BackgroundScopeThread) = Some("thread"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeServerConfig {
    pub r#type: lit::ServerConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeVcsStatus {
    pub r#type: lit::VcsStatus,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeDiagnostics {
    pub r#type: lit::Diagnostics,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundScopeThread {
    pub r#type: lit::Thread,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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
    /// How long ago the user last used a window on this computer. A phone does not say.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some",
        serialize_with = "json::numbers"
    )]
    pub idle_ms: Option<f64>,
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
    /// The waiting messages that are edited in this window. They do not start until it leaves them
    /// out, or for a while after its connection is gone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited_messages: Vec<EditedMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct EditedMessage {
    pub thread_id: ThreadId,
    pub run_id: RunId,
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(128)])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
