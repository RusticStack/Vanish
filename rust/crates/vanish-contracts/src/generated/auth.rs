//! Types of `packages/contracts/src/auth.ts`.

use serde::{Serialize, Deserialize, Deserializer};
use serde::de::Error as _;
#[allow(unused_imports)]
use crate::*;
use crate::check::{self, Rule};
use crate::json;
use crate::de;
use crate::lit;

string_enum! {
pub enum AuthClientMetadataDeviceType {
Desktop = "desktop",
Mobile = "mobile",
Tablet = "tablet",
Bot = "bot",
Unknown = "unknown",
}
}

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
pub enum AuthGrantScope {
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
SourceControlWrite = "source-control:write",
AccessRead = "access:read",
AccessWrite = "access:write",
}
}

string_enum! {
pub enum AuthMcpClientAccess {
ReadOnly = "read-only",
ApprovalRequired = "approval-required",
AutoAcceptEdits = "auto-accept-edits",
Auto = "auto",
FullAccess = "full-access",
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
pub struct AuthAccessSnapshot {
pub pairing_links: Vec<AuthPairingLink>,
pub client_sessions: Vec<AuthClientSession>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthPairingLink {
#[serde(deserialize_with = "de_string")]
pub id: String,
pub scopes: Vec<AuthEnvironmentScope>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_some_option_vec_auth_environment_scope")]
pub permissions: Option<Vec<AuthEnvironmentScope>>,
#[serde(deserialize_with = "de_string")]
pub subject: String,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub label: Option<String>,
pub created_at: DateTimeUtc,
pub expires_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthClientSession {
pub session_id: AuthSessionId,
#[serde(deserialize_with = "de_string")]
pub subject: String,
pub scopes: Vec<AuthEnvironmentScope>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_some_option_vec_auth_environment_scope")]
pub permissions: Option<Vec<AuthEnvironmentScope>>,
pub method: ServerAuthSessionMethod,
pub client: AuthClientMetadata,
pub issued_at: DateTimeUtc,
pub expires_at: DateTimeUtc,
#[serde(deserialize_with = "de::required")]
pub last_connected_at: Option<DateTimeUtc>,
pub connected: bool,
pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthClientMetadata {
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub label: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub ip_address: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub user_agent: Option<String>,
pub device_type: AuthClientMetadataDeviceType,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub os: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub browser: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAccessStreamClientRemovedEvent {
pub version: lit::N1,
#[serde(serialize_with = "json::numbers")]
pub revision: f64,
pub r#type: lit::ClientRemoved,
pub payload: AuthAccessStreamClientRemovedEventPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAccessStreamClientRemovedEventPayload {
pub session_id: AuthSessionId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAccessStreamClientUpsertedEvent {
pub version: lit::N1,
#[serde(serialize_with = "json::numbers")]
pub revision: f64,
pub r#type: lit::ClientUpserted,
pub payload: AuthClientSession,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAccessStreamError {
#[serde(rename = "_tag")]
pub tag: lit::AuthAccessStreamError,
pub message: String,
}

tagged_union! {
pub enum AuthAccessStreamEvent: "type" {
Snapshot(AuthAccessStreamSnapshotEvent) = Some("snapshot"),
PairingLinkUpserted(AuthAccessStreamPairingLinkUpsertedEvent) = Some("pairingLinkUpserted"),
PairingLinkRemoved(AuthAccessStreamPairingLinkRemovedEvent) = Some("pairingLinkRemoved"),
ClientUpserted(Box<AuthAccessStreamClientUpsertedEvent>) = Some("clientUpserted"),
ClientRemoved(AuthAccessStreamClientRemovedEvent) = Some("clientRemoved"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAccessStreamSnapshotEvent {
pub version: lit::N1,
#[serde(serialize_with = "json::numbers")]
pub revision: f64,
pub r#type: lit::Snapshot,
pub payload: AuthAccessSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAccessStreamPairingLinkUpsertedEvent {
pub version: lit::N1,
#[serde(serialize_with = "json::numbers")]
pub revision: f64,
pub r#type: lit::PairingLinkUpserted,
pub payload: AuthPairingLink,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAccessStreamPairingLinkRemovedEvent {
pub version: lit::N1,
#[serde(serialize_with = "json::numbers")]
pub revision: f64,
pub r#type: lit::PairingLinkRemoved,
pub payload: AuthAccessStreamPairingLinkRemovedEventPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthAccessStreamPairingLinkRemovedEventPayload {
#[serde(deserialize_with = "de_string")]
pub id: String,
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
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_some_option_vec_auth_environment_scope")]
pub permissions: Option<Vec<AuthEnvironmentScope>>,
pub session_method: ServerAuthSessionMethod,
pub expires_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthClientPresentationMetadata {
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub label: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub device_type: Option<AuthClientMetadataDeviceType>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub os: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_i64")]
pub os_major_version: Option<i64>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub device_model: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub surface: Option<ClientSurface>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub web_deployment: Option<ClientWebDeployment>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub browser: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub app_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AuthCreatePairingCredentialInput {
BindToSessionKey(AuthCreatePairingCredentialInputBindToSessionKey),
Member1(AuthCreatePairingCredentialInputMember1),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthCreatePairingCredentialInputBindToSessionKey {
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub label: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub scopes: Option<Vec<AuthGrantScope>>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub access: Option<AuthMcpClientAccess>,
#[serde(default, skip_serializing_if = "Option::is_none")]
pub purpose: Option<()>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub bind_to_session_key: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthCreatePairingCredentialInputMember1 {
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub label: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub scopes: Option<Vec<AuthGrantScope>>,
pub access: AuthMcpClientAccess,
pub purpose: lit::PeerLink,
}

tagged_union! {
pub enum AuthMcpApprovalDecision: "_tag" {
Deny(AuthMcpApprovalDecisionDeny) = Some("deny"),
PairingCode(AuthMcpApprovalDecisionPairingCode) = Some("pairing-code"),
BrowserSession(AuthMcpApprovalDecisionBrowserSession) = Some("browser-session"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpApprovalDecisionDeny {
#[serde(rename = "_tag")]
pub tag: lit::Deny,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpApprovalDecisionPairingCode {
#[serde(rename = "_tag")]
pub tag: lit::PairingCode,
pub access: AuthMcpClientAccess,
#[serde(deserialize_with = "de_string")]
pub code: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpApprovalDecisionBrowserSession {
#[serde(rename = "_tag")]
pub tag: lit::BrowserSession,
pub access: AuthMcpClientAccess,
pub csrf_token: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpApprovalDecisionRequest {
pub authorization: AuthMcpAuthorizationRequest,
pub decision: AuthMcpApprovalDecision,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpAuthorizationRequest {
#[serde(rename = "response_type", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub response_type: Option<String>,
#[serde(rename = "client_id", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub client_id: Option<String>,
#[serde(rename = "redirect_uri", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub redirect_uri: Option<String>,
#[serde(rename = "code_challenge", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub code_challenge: Option<String>,
#[serde(rename = "code_challenge_method", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub code_challenge_method: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub state: Option<Redacted<String>>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub resource: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpApprovalDetails {
pub client_name: String,
pub redirect_host: String,
pub environment_host: String,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub csrf_token: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub one_click_access: Option<Vec<AuthMcpClientAccess>>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub runtime_mode_ceiling: Option<AuthMcpApprovalDetailsRuntimeModeCeiling>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpApprovalDetailsRuntimeModeCeiling {
pub organization: String,
pub max_runtime_mode: RuntimeMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpApprovalError {
#[serde(rename = "_tag")]
pub tag: lit::AuthMcpApprovalError,
pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpApprovalRedirect {
pub redirect_to: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpAuthorizationServerMetadata {
pub issuer: String,
#[serde(rename = "authorization_endpoint")]
pub authorization_endpoint: String,
#[serde(rename = "token_endpoint")]
pub token_endpoint: String,
#[serde(rename = "registration_endpoint")]
pub registration_endpoint: String,
#[serde(rename = "revocation_endpoint", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub revocation_endpoint: Option<String>,
#[serde(rename = "response_types_supported")]
pub response_types_supported: Vec<lit::Code>,
#[serde(rename = "grant_types_supported")]
pub grant_types_supported: Vec<lit::AuthorizationCode>,
#[serde(rename = "code_challenge_methods_supported")]
pub code_challenge_methods_supported: Vec<lit::S256>,
#[serde(rename = "token_endpoint_auth_methods_supported")]
pub token_endpoint_auth_methods_supported: Vec<lit::None>,
#[serde(rename = "scopes_supported")]
pub scopes_supported: Vec<AuthEnvironmentScope>,
#[serde(rename = "authorization_response_iss_parameter_supported")]
pub authorization_response_iss_parameter_supported: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpClientRegistration {
#[serde(rename = "client_name", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub client_name: Option<String>,
#[serde(rename = "software_id", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub software_id: Option<String>,
#[serde(rename = "redirect_uris", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub redirect_uris: Option<Vec<String>>,
#[serde(rename = "token_endpoint_auth_method", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub token_endpoint_auth_method: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpProtectedResourceMetadata {
pub resource: String,
#[serde(rename = "authorization_servers")]
pub authorization_servers: Vec<String>,
#[serde(rename = "scopes_supported")]
pub scopes_supported: Vec<AuthEnvironmentScope>,
#[serde(rename = "bearer_methods_supported")]
pub bearer_methods_supported: Vec<lit::Header>,
#[serde(rename = "resource_name")]
pub resource_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpRegisteredClient {
#[serde(rename = "client_id")]
pub client_id: String,
#[serde(rename = "client_name")]
pub client_name: String,
#[serde(rename = "redirect_uris")]
pub redirect_uris: Vec<String>,
#[serde(rename = "grant_types")]
pub grant_types: Vec<lit::AuthorizationCode>,
#[serde(rename = "response_types")]
pub response_types: Vec<lit::Code>,
#[serde(rename = "token_endpoint_auth_method")]
pub token_endpoint_auth_method: lit::None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpRegistrationError {
pub error: AuthMcpRegistrationErrorError,
#[serde(rename = "error_description")]
pub error_description: String,
}

string_enum! {
pub enum AuthMcpRegistrationErrorError {
InvalidClientMetadata = "invalid_client_metadata",
InvalidRedirectUri = "invalid_redirect_uri",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpRevokeRequest {
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub token: Option<Redacted<String>>,
#[serde(rename = "token_type_hint", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub token_type_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpTokenError {
pub error: AuthMcpTokenErrorError,
#[serde(rename = "error_description")]
pub error_description: String,
}

string_enum! {
pub enum AuthMcpTokenErrorError {
InvalidRequest = "invalid_request",
InvalidClient = "invalid_client",
InvalidGrant = "invalid_grant",
UnsupportedGrantType = "unsupported_grant_type",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpTokenRequest {
#[serde(rename = "grant_type", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub grant_type: Option<String>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub code: Option<Redacted<String>>,
#[serde(rename = "redirect_uri", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub redirect_uri: Option<String>,
#[serde(rename = "client_id", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub client_id: Option<String>,
#[serde(rename = "code_verifier", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub code_verifier: Option<Redacted<String>>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub resource: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMcpTokenResult {
#[serde(rename = "access_token")]
pub access_token: String,
#[serde(rename = "token_type")]
pub token_type: lit::Bearer,
#[serde(rename = "expires_in", serialize_with = "json::numbers")]
pub expires_in: f64,
pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthPairingCredentialResult {
#[serde(deserialize_with = "de_string")]
pub id: String,
#[serde(deserialize_with = "de_string")]
pub credential: String,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub label: Option<String>,
pub expires_at: DateTimeUtc,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub purpose: Option<lit::PeerLink>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub access: Option<AuthMcpClientAccess>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthRevokeClientSessionInput {
pub session_id: AuthSessionId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthRevokePairingLinkInput {
#[serde(deserialize_with = "de_string")]
pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthSessionState {
pub authenticated: bool,
pub auth: ServerAuthDescriptor,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub scopes: Option<Vec<AuthEnvironmentScope>>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_some_option_vec_auth_environment_scope")]
pub permissions: Option<Vec<AuthEnvironmentScope>>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub session_method: Option<ServerAuthSessionMethod>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub session_id: Option<AuthSessionId>,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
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
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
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
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub scope: Option<String>,
#[serde(rename = "client_label", default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
pub client_label: Option<String>,
#[serde(rename = "client_device_type", default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub client_device_type: Option<AuthClientMetadataDeviceType>,
#[serde(rename = "client_os", default, skip_serializing_if = "Option::is_none", deserialize_with = "de_option_string")]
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
pub ticket: Redacted<String>,
pub expires_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentAuthorizationError {
#[serde(rename = "_tag")]
pub tag: lit::EnvironmentAuthorizationError,
pub message: String,
pub required_scope: AuthEnvironmentScope,
#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "de::some")]
pub required_permission: Option<String>,
}

pub type AuthEnvironmentScopes = Vec<AuthEnvironmentScope>;

pub type AuthGrantScopes = Vec<AuthGrantScope>;

fn check_string(v: &mut String) -> check::Checked {
check::text(v, &[Rule::Trim, Rule::NonBlank])?;
Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
let mut value = <String>::deserialize(d)?;
check_string(&mut value).map_err(D::Error::custom)?;
Ok(value)
}

fn de_some_option_vec_auth_environment_scope<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<AuthEnvironmentScope>>, D::Error> {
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
