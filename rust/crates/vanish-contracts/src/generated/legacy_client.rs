//! What today's TypeScript client needs to connect. Nothing here signs anyone in.

use crate::check::{self, Rule};
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum AuthEnvironmentScope {
OrchestrationRead = "orchestration:read",
OrchestrationOperate = "orchestration:operate",
SettingsWrite = "settings:write",
ProvidersManage = "providers:manage",
EnvironmentMaintain = "environment:maintain",
PreviewOperate = "preview:operate",
DiagnosticsRead = "diagnostics:read",
TerminalRead = "terminal:read",
TerminalOperate = "terminal:operate",
FilesystemRead = "filesystem:read",
FilesystemWrite = "filesystem:write",
ReviewWrite = "review:write",
SourceControlWrite = "source-control:write",
AccessRead = "access:read",
AccessWrite = "access:write",
}
}

string_enum! {
pub enum AuthWebSocketTicketUse {
Rpc = "rpc",
Media = "media",
}
}

string_enum! {
pub enum ServerAuthBootstrapMethod {
DesktopBootstrap = "desktop-bootstrap",
OneTimeToken = "one-time-token",
}
}

string_enum! {
pub enum ServerAuthPolicy {
DesktopManagedLocal = "desktop-managed-local",
LoopbackBrowser = "loopback-browser",
RemoteReachable = "remote-reachable",
UnsafeNoAuth = "unsafe-no-auth",
}
}

string_enum! {
pub enum ServerAuthSessionMethod {
BrowserSessionCookie = "browser-session-cookie",
BearerAccessToken = "bearer-access-token",
DpopAccessToken = "dpop-access-token",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAccessTokenResult {
    #[serde(rename = "access_token", deserialize_with = "de_string")]
    pub access_token: String,
    #[serde(rename = "issued_token_type")]
    pub issued_token_type: lit::UrnIetfParamsOauthTokenTypeAccessToken,
    #[serde(rename = "token_type")]
    pub token_type: AuthAccessTokenResultTokenType,
    #[serde(rename = "expires_in", serialize_with = "json::numbers")]
    pub expires_in: f64,
    #[serde(deserialize_with = "de_string")]
    pub scope: String,
}

string_enum! {
pub enum AuthAccessTokenResultTokenType {
Bearer = "Bearer",
DPoP = "DPoP",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthBrowserSessionRequest {
    #[serde(deserialize_with = "de_string")]
    pub credential: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthBrowserSessionResult {
    pub authenticated: lit::True,
    pub scopes: Vec<AuthEnvironmentScope>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_auth_environment_scope"
    )]
    pub permissions: Option<Vec<AuthEnvironmentScope>>,
    pub session_method: ServerAuthSessionMethod,
    pub expires_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthSessionState {
    pub authenticated: bool,
    pub auth: ServerAuthDescriptor,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub scopes: Option<Vec<AuthEnvironmentScope>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_auth_environment_scope"
    )]
    pub permissions: Option<Vec<AuthEnvironmentScope>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub session_method: Option<ServerAuthSessionMethod>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub session_id: Option<AuthSessionId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub expires_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerAuthDescriptor {
    pub policy: ServerAuthPolicy,
    pub bootstrap_methods: Vec<ServerAuthBootstrapMethod>,
    pub session_methods: Vec<ServerAuthSessionMethod>,
    #[serde(deserialize_with = "de_string")]
    pub session_cookie_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub server_update_scope: Option<lit::EnvironmentMaintain>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthTokenExchangeRequest {
    #[serde(rename = "grant_type")]
    pub grant_type: lit::UrnIetfParamsOauthGrantTypeTokenExchange,
    #[serde(rename = "subject_token", deserialize_with = "de_string")]
    pub subject_token: String,
    #[serde(rename = "subject_token_type")]
    pub subject_token_type: AuthTokenExchangeRequestSubjectTokenType,
    #[serde(rename = "requested_token_type")]
    pub requested_token_type: lit::UrnIetfParamsOauthTokenTypeAccessToken,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub scope: Option<String>,
    #[serde(
        rename = "client_label",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub client_label: Option<String>,
    #[serde(
        rename = "client_device_type",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub client_device_type: Option<AuthClientMetadataDeviceType>,
    #[serde(
        rename = "client_os",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub client_os: Option<String>,
}

string_enum! {
pub enum AuthTokenExchangeRequestSubjectTokenType {
UrnT3ParamsOauthTokenTypeEnvironmentBootstrap = "urn:t3:params:oauth:token-type:environment-bootstrap",
UrnIetfParamsOauthTokenTypeAccessToken = "urn:ietf:params:oauth:token-type:access_token",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthWebSocketTicketParams {
    pub r#use: AuthWebSocketTicketUse,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthWebSocketTicketResult {
    #[serde(deserialize_with = "de_redacted_string")]
    pub ticket: Redacted<String>,
    pub expires_at: DateTimeUtc,
}

pub type AuthEnvironmentScopes = Vec<AuthEnvironmentScope>;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_some_option_vec_auth_environment_scope<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<AuthEnvironmentScope>>, D::Error> {
    Ok(de::some::<D, de::Readable<AuthEnvironmentScope>>(d)?.map(|v| v.0))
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

fn check_redacted_string(v: &mut Redacted<String>) -> check::Checked {
    check::text((v).expose_mut(), &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_redacted_string<'de, D: Deserializer<'de>>(d: D) -> Result<Redacted<String>, D::Error> {
    let mut value = <Redacted<String>>::deserialize(d)?;
    check_redacted_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
