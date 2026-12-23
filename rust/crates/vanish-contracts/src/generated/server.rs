//! Types of `packages/contracts/src/server.ts`.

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
pub enum OtlpEndpointSource {
Environment = "environment",
Bootstrap = "bootstrap",
Settings = "settings",
}
}

string_enum! {
pub enum OtlpSignal {
Traces = "traces",
Metrics = "metrics",
Logs = "logs",
}
}

string_enum! {
pub enum ProviderRuntimeModeLimitReason {
ManagedSettings = "managed-settings",
UserSettings = "user-settings",
ProjectSettings = "project-settings",
Settings = "settings",
}
}

string_enum! {
pub enum ServerDirectEndpointKind {
Lan = "lan",
Tailnet = "tailnet",
}
}

string_enum! {
pub enum ServerProcessResourceHistoryFailureTag {
ProcessDiagnosticsQueryTimeoutError = "ProcessDiagnosticsQueryTimeoutError",
ProcessDiagnosticsQueryFailedError = "ProcessDiagnosticsQueryFailedError",
ProcessDiagnosticsServerProcessSignalError = "ProcessDiagnosticsServerProcessSignalError",
ProcessDiagnosticsNotDescendantError = "ProcessDiagnosticsNotDescendantError",
ProcessDiagnosticsSignalFailedError = "ProcessDiagnosticsSignalFailedError",
}
}

string_enum! {
pub enum ServerProcessSignal {
Sigint = "SIGINT",
Sigkill = "SIGKILL",
}
}

string_enum! {
pub enum ServerProviderAuthStatus {
Authenticated = "authenticated",
Unauthenticated = "unauthenticated",
Unknown = "unknown",
}
}

string_enum! {
pub enum ServerProviderAvailability {
Available = "available",
Unavailable = "unavailable",
}
}

string_enum! {
pub enum ServerProviderCompatibilityStatus {
Unknown = "unknown",
Supported = "supported",
Graceful = "graceful",
Unsupported = "unsupported",
Broken = "broken",
}
}

string_enum! {
pub enum ServerProviderState {
Ready = "ready",
Warning = "warning",
Error = "error",
Disabled = "disabled",
}
}

string_enum! {
pub enum ServerProviderUpdateStatus {
Idle = "idle",
Queued = "queued",
Running = "running",
Succeeded = "succeeded",
Failed = "failed",
Unchanged = "unchanged",
}
}

string_enum! {
pub enum ServerProviderVersionAdvisoryStatus {
Unknown = "unknown",
Current = "current",
BehindLatest = "behind_latest",
}
}

string_enum! {
pub enum ServerSelfUpdateProgressStage {
Downloading = "downloading",
Installing = "installing",
}
}

string_enum! {
pub enum ServerTraceDiagnosticsErrorKind {
TraceFileNotFound = "trace-file-not-found",
TraceFileReadFailed = "trace-file-read-failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct CompactServerConfig {
    pub environment: ExecutionEnvironmentDescriptor,
    #[cfg(feature = "legacy-client")]
    pub auth: ServerAuthDescriptor,
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub hostname: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub home_directory: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub keybindings_config_path: String,
    #[serde(deserialize_with = "de_vec_resolved_keybinding_rule")]
    pub keybindings: Vec<ResolvedKeybindingRule>,
    #[serde(deserialize_with = "de_plain_vec_server_config_issue")]
    pub issues: Vec<ServerConfigIssue>,
    #[serde(deserialize_with = "de_plain_vec_server_provider")]
    pub providers: Vec<ServerProvider>,
    #[serde(deserialize_with = "de_plain_vec_editor_id")]
    pub available_editors: Vec<EditorId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_remote_open_target"
    )]
    pub remote_open_targets: Option<Vec<RemoteOpenTarget>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_server_direct_endpoint"
    )]
    pub direct_endpoints: Option<Vec<ServerDirectEndpoint>>,
    pub observability: ServerObservability,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub settings: Option<ServerSettingsFullWire>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub managed_policy: Option<ManagedPolicySummary>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_resume_completion_marker: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_thread_families: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_link_metadata: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_older_settled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_reveal_in_file_manager: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_reveal_in_file_manager_kind: Option<FileManagerRevealKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_resume_completion_marker: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_snapshot_pagination: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_find: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_find_progressive: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_find_server_skills: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub feature_flags: Option<ServerFeatureFlags>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub secret_provider_settings: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub secret_references: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub secret_request_references: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pasted_secret_files: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pasted_secret_references: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub scratch_workspace_root: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub new_projects_root: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_event_loop_stall: Option<ServerEventLoopStall>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub server_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_themes: Option<Vec<EnvironmentTheme>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_usage_limit_source_snapshot"
    )]
    pub usage_limit_sources: Option<Vec<UsageLimitSourceSnapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_pressure: Option<HostPressure>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sparse_settings: Option<IndexMap<String, Value>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_vec_provider_opt"
    )]
    pub model_capability_profiles: Option<IndexMap<String, Vec<ProviderOptionDescriptor>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub keybindings_overrides_only: Option<lit::True>,
}
checked!(CompactServerConfig, check_compact_server_config);

tagged_union! {
pub enum ServerConfigIssue: "kind" {
KeybindingsMalformedConfig(ServerConfigIssueKeybindingsMalformedConfig) = Some("keybindings.malformed-config"),
KeybindingsInvalidEntry(ServerConfigIssueKeybindingsInvalidEntry) = Some("keybindings.invalid-entry"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigIssueKeybindingsMalformedConfig {
    pub kind: lit::KeybindingsMalformedConfig,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigIssueKeybindingsInvalidEntry {
    pub kind: lit::KeybindingsInvalidEntry,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    #[serde(serialize_with = "json::numbers")]
    pub index: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProvider {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mcp_startup_failures: Option<Vec<McpStartupFailure>>,
    pub instance_id: ProviderInstanceId,
    pub driver: ProviderDriverKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub display_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub accent_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<ServerProviderContinuation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_interaction_mode_toggle: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reports_context_window: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_runtime_mode"
    )]
    pub supported_runtime_modes: Option<Vec<RuntimeMode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_conversation_rollback: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_text_generation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub investigates_checkout: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<ServerProviderSetup>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub runtime_paths: Option<ServerProviderRuntimePaths>,
    pub enabled: bool,
    pub installed: bool,
    #[serde(deserialize_with = "de_option_string_3")]
    pub version: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub installed_version: Option<Option<String>>,
    pub status: ServerProviderState,
    pub auth: ServerProviderAuth,
    pub checked_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability: Option<ServerProviderAvailability>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub unavailable_reason: Option<String>,
    pub models: Vec<ServerProviderModel>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub models_retained: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub models_incomplete: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub update_required_models: Option<Vec<ServerProviderUpdateRequiredModel>>,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_server_provider_slash_command"
    )]
    pub slash_commands: Vec<ServerProviderSlashCommand>,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_server_provider_skill"
    )]
    pub skills: Vec<ServerProviderSkill>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub workspace_snapshots: Option<Vec<ServerProviderWorkspaceSnapshot>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub workspace_rescanned_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limits: Option<ServerProviderUsageLimits>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub version_advisory: Option<ServerProviderVersionAdvisory>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compatibility_advisory: Option<ServerProviderCompatibilityAdvisory>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub update_state: Option<ServerProviderUpdateState>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub catalog_digest: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub loaded_catalog_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStartupFailure {
    pub name: String,
    pub can_disable: bool,
    pub defined_by: McpStartupFailureDefinedBy,
    #[serde(deserialize_with = "de::required")]
    pub project_id: Option<ProjectId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sign_in: Option<McpStartupFailureSignIn>,
}

string_enum! {
pub enum McpStartupFailureDefinedBy {
Agent = "agent",
Settings = "settings",
Project = "project",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStartupFailureSignIn {
    pub thread_id: ThreadId,
    pub provider_thread_id: ProviderThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderContinuation {
    #[serde(deserialize_with = "de_string")]
    pub group_key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderSetup {
    pub can_authenticate: bool,
    pub can_install: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub documentation_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderRuntimePaths {
    #[serde(deserialize_with = "de_string")]
    pub home_path: String,
    #[serde(deserialize_with = "de_option_string_3")]
    pub shadow_home_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderAuth {
    pub status: ServerProviderAuthStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub r#type: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_sharing: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub profile_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub workspace_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_unknown: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderModel {
    #[serde(deserialize_with = "de_string")]
    pub slug: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub short_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub sub_provider: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub aliases: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<lit::New>,
    pub is_custom: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_default: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_legacy: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_text_generation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_audio_input: Option<bool>,
    #[serde(deserialize_with = "de::required")]
    pub capabilities: Option<ModelCapabilities>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderUpdateRequiredModel {
    #[serde(deserialize_with = "de_string")]
    pub slug: String,
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<lit::New>,
    #[serde(deserialize_with = "de_string")]
    pub min_version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderSlashCommand {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<ServerProviderSlashCommandInput>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderSlashCommandInput {
    #[serde(deserialize_with = "de_string")]
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderSkill {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub description: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub scope: Option<String>,
    pub enabled: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub display_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub short_description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_invocation_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_invocable: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderWorkspaceSnapshot {
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub fallback_cwd: Option<String>,
    pub checked_at: String,
    pub slash_commands: Vec<ServerProviderSlashCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slash_commands_pending: Option<bool>,
    pub skills: Vec<ServerProviderSkill>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_descriptors: Option<Vec<ProviderOptionDescriptor>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Vec<ServerProviderModel>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_pending: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderVersionAdvisory {
    pub status: ServerProviderVersionAdvisoryStatus,
    #[serde(deserialize_with = "de_option_string_3")]
    pub current_version: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub latest_version: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub update_command: Option<String>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub can_update: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub can_install_version: Option<bool>,
    #[serde(deserialize_with = "de::required")]
    pub checked_at: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderCompatibilityAdvisory {
    pub status: ServerProviderCompatibilityStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub latest_version_status: Option<ServerProviderCompatibilityStatus>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub message: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub recommended_version: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub recommended_range: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderUpdateState {
    pub status: ServerProviderUpdateStatus,
    #[serde(deserialize_with = "de::required")]
    pub started_at: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub finished_at: Option<String>,
    #[serde(deserialize_with = "de_option_string_3")]
    pub message: Option<String>,
    #[serde(deserialize_with = "de_option_string_3_2")]
    pub output: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDirectEndpoint {
    pub kind: ServerDirectEndpointKind,
    #[serde(deserialize_with = "de_string")]
    pub http_base_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerObservability {
    #[serde(deserialize_with = "de_string")]
    pub logs_directory_path: String,
    pub local_tracing_enabled: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub otlp_traces_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otlp_traces_source: Option<OtlpEndpointSource>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub otlp_traces_variable: Option<String>,
    pub otlp_traces_enabled: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub otlp_metrics_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otlp_metrics_source: Option<OtlpEndpointSource>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub otlp_metrics_variable: Option<String>,
    pub otlp_metrics_enabled: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub otlp_logs_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otlp_logs_source: Option<OtlpEndpointSource>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub otlp_logs_variable: Option<String>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub otlp_logs_enabled: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub browser_trace_upload: Option<ServerObservabilityBrowserTraceUpload>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerObservabilityBrowserTraceUpload {
    pub gzip: bool,
    pub sample_routine_spans: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerFeatureFlags {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub secret_providers: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerEventLoopStall {
    pub detected_at: String,
    #[serde(deserialize_with = "de_u64")]
    pub duration_ms: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some",
        serialize_with = "json::numbers"
    )]
    pub load_average: Option<f64>,
    #[serde(deserialize_with = "de_u64_2")]
    pub cpu_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentTheme {
    #[serde(deserialize_with = "de_string_2")]
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<lit::N1>,
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
    pub appearance: DeviceAppearance,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub canvas: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub accent: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_string"
    )]
    pub colors: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variants: Option<EnvironmentThemeVariants>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub css: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_6"
    )]
    pub background: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentThemeVariants {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_string"
    )]
    pub light: Option<IndexMap<String, String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_string"
    )]
    pub dark: Option<IndexMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseMigrationProgress {
    #[serde(deserialize_with = "de_u64_3")]
    pub current: u64,
    #[serde(deserialize_with = "de_u64_3")]
    pub total: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub long: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateCommitInput {
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentThemeFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<lit::N1>,
    #[serde(deserialize_with = "de_string_3")]
    pub name: String,
    pub appearance: DeviceAppearance,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub canvas: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub accent: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_string"
    )]
    pub colors: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variants: Option<EnvironmentThemeVariants>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_5"
    )]
    pub css: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtlpEndpointCheckInput {
    pub signal: OtlpSignal,
    #[serde(deserialize_with = "de_string_4")]
    pub url: String,
}

tagged_union! {
pub enum OtlpEndpointCheckResult: "_tag" {
Accepted(OtlpEndpointCheckResultAccepted) = Some("Accepted"),
Rejected(OtlpEndpointCheckResultRejected) = Some("Rejected"),
Unreachable(OtlpEndpointCheckResultUnreachable) = Some("Unreachable"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtlpEndpointCheckResultAccepted {
    #[serde(rename = "_tag")]
    pub tag: lit::Accepted,
    #[serde(serialize_with = "json::numbers")]
    pub latency_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtlpEndpointCheckResultRejected {
    #[serde(rename = "_tag")]
    pub tag: lit::Rejected,
    #[serde(serialize_with = "json::numbers")]
    pub status: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtlpEndpointCheckResultUnreachable {
    #[serde(rename = "_tag")]
    pub tag: lit::Unreachable,
    pub timed_out: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRuntimeModeLimit {
    pub mode: RuntimeMode,
    pub reason: ProviderRuntimeModeLimitReason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRuntimeModeLimitsInput {
    pub instance_id: ProviderInstanceId,
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRuntimeModeLimitsResult {
    #[serde(deserialize_with = "de_plain_vec_provider_runtime_mode_limit")]
    pub limits: Vec<ProviderRuntimeModeLimit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub environment: ExecutionEnvironmentDescriptor,
    #[cfg(feature = "legacy-client")]
    pub auth: ServerAuthDescriptor,
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub hostname: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub home_directory: Option<String>,
    #[serde(deserialize_with = "de_string")]
    pub keybindings_config_path: String,
    #[serde(deserialize_with = "de_vec_resolved_keybinding_rule")]
    pub keybindings: Vec<ResolvedKeybindingRule>,
    #[serde(deserialize_with = "de_plain_vec_server_config_issue")]
    pub issues: Vec<ServerConfigIssue>,
    #[serde(deserialize_with = "de_plain_vec_server_provider")]
    pub providers: Vec<ServerProvider>,
    #[serde(deserialize_with = "de_plain_vec_editor_id")]
    pub available_editors: Vec<EditorId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_remote_open_target"
    )]
    pub remote_open_targets: Option<Vec<RemoteOpenTarget>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_server_direct_endpoint"
    )]
    pub direct_endpoints: Option<Vec<ServerDirectEndpoint>>,
    pub observability: ServerObservability,
    pub settings: ServerSettingsFullWire,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub managed_policy: Option<ManagedPolicySummary>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_resume_completion_marker: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_thread_families: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_link_metadata: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_older_settled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_reveal_in_file_manager: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_reveal_in_file_manager_kind: Option<FileManagerRevealKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_resume_completion_marker: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_snapshot_pagination: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_find: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_find_progressive: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_find_server_skills: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub feature_flags: Option<ServerFeatureFlags>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub secret_provider_settings: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub secret_references: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub secret_request_references: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pasted_secret_files: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pasted_secret_references: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub scratch_workspace_root: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub new_projects_root: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_event_loop_stall: Option<ServerEventLoopStall>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub server_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_themes: Option<Vec<EnvironmentTheme>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_usage_limit_source_snapshot"
    )]
    pub usage_limit_sources: Option<Vec<UsageLimitSourceSnapshot>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_pressure: Option<HostPressure>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigCheckStampsUpdatedPayload {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_server_provider_check_stamp"
    )]
    pub providers: Option<Vec<ServerProviderCheckStamp>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_usage_limit_source_check_stam"
    )]
    pub usage_limit_sources: Option<Vec<UsageLimitSourceCheckStamp>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderCheckStamp {
    pub instance_id: ProviderInstanceId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub checked_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub usage_limits_checked_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub version_advisory_checked_at: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimitSourceCheckStamp {
    pub id: UsageLimitSourceId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub checked_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigDiscoveryUpdatedPayload {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_editor_id"
    )]
    pub available_editors: Option<Vec<EditorId>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_reveal_in_file_manager: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_reveal_in_file_manager_kind: Option<FileManagerRevealKind>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_remote_open_target"
    )]
    pub remote_open_targets: Option<Vec<RemoteOpenTarget>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_server_direct_endpoint"
    )]
    pub direct_endpoints: Option<Vec<ServerDirectEndpoint>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigEnvironmentThemesUpdatedPayload {
    pub themes: Vec<EnvironmentTheme>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigKeybindingsUpdatedPayload {
    #[serde(deserialize_with = "de_vec_resolved_keybinding_rule")]
    pub keybindings: Vec<ResolvedKeybindingRule>,
    #[serde(deserialize_with = "de_plain_vec_server_config_issue")]
    pub issues: Vec<ServerConfigIssue>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub overrides_only: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigProviderStatusDeltasPayload {
    #[serde(deserialize_with = "de_plain_vec_server_provider_delta")]
    pub providers: Vec<ServerProviderDelta>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_vec_provider_opt"
    )]
    pub model_capability_profiles: Option<IndexMap<String, Vec<ProviderOptionDescriptor>>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderDelta {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mcp_startup_failures: Option<Vec<McpStartupFailure>>,
    pub instance_id: ProviderInstanceId,
    pub driver: ProviderDriverKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub display_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub accent_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<ServerProviderContinuation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_interaction_mode_toggle: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reports_context_window: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_plain_opt_option_vec_runtime_mode"
    )]
    pub supported_runtime_modes: Option<Vec<RuntimeMode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_conversation_rollback: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_text_generation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub investigates_checkout: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<ServerProviderSetup>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub runtime_paths: Option<ServerProviderRuntimePaths>,
    pub enabled: bool,
    pub installed: bool,
    #[serde(deserialize_with = "de_option_string_3")]
    pub version: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub installed_version: Option<Option<String>>,
    pub status: ServerProviderState,
    pub auth: ServerProviderAuth,
    pub checked_at: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability: Option<ServerProviderAvailability>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub unavailable_reason: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub models: Option<Vec<ServerProviderModel>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub models_retained: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub models_incomplete: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub update_required_models: Option<Vec<ServerProviderUpdateRequiredModel>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub slash_commands: Option<Vec<ServerProviderSlashCommand>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub skills: Option<Vec<ServerProviderSkill>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub workspace_snapshots: Option<Vec<ServerProviderWorkspaceSnapshot>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub workspace_rescanned_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limits: Option<ServerProviderUsageLimits>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub version_advisory: Option<ServerProviderVersionAdvisory>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compatibility_advisory: Option<ServerProviderCompatibilityAdvisory>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub update_state: Option<ServerProviderUpdateState>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub catalog_digest: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub loaded_catalog_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigProviderStatusesPayload {
    #[serde(deserialize_with = "de_plain_vec_server_provider")]
    pub providers: Vec<ServerProvider>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_vec_provider_opt"
    )]
    pub model_capability_profiles: Option<IndexMap<String, Vec<ProviderOptionDescriptor>>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigSettingsUpdatedPayload {
    pub settings: ServerSettingsFullWire,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamCheckStampsUpdatedEvent {
    pub version: lit::N1,
    pub r#type: lit::CheckStampsUpdated,
    pub payload: ServerConfigCheckStampsUpdatedPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamCompactSnapshotEvent {
    pub version: lit::N1,
    pub r#type: lit::CompactSnapshot,
    pub config: CompactServerConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamDiscoveryUpdatedEvent {
    pub version: lit::N1,
    pub r#type: lit::DiscoveryUpdated,
    pub payload: ServerConfigDiscoveryUpdatedPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamEnvironmentThemesUpdatedEvent {
    pub version: lit::N1,
    pub r#type: lit::EnvironmentThemesUpdated,
    pub payload: ServerConfigEnvironmentThemesUpdatedPayload,
}

tagged_union! {
pub enum ServerConfigStreamEvent: "type" {
Snapshot(Box<ServerConfigStreamSnapshotEvent>) = Some("snapshot"),
CompactSnapshot(Box<ServerConfigStreamCompactSnapshotEvent>) = Some("compactSnapshot"),
SnapshotUnchanged(ServerConfigStreamSnapshotUnchangedEvent) = Some("snapshotUnchanged"),
KeybindingsUpdated(ServerConfigStreamKeybindingsUpdatedEvent) = Some("keybindingsUpdated"),
ProviderStatuses(ServerConfigStreamProviderStatusesEvent) = Some("providerStatuses"),
ProviderStatusDeltas(ServerConfigStreamProviderStatusDeltasEvent) = Some("providerStatusDeltas"),
SettingsUpdated(Box<ServerConfigStreamSettingsUpdatedEvent>) = Some("settingsUpdated"),
SettingsPatched(ServerConfigStreamSettingsPatchedEvent) = Some("settingsPatched"),
EnvironmentThemesUpdated(ServerConfigStreamEnvironmentThemesUpdatedEvent) = Some("environmentThemesUpdated"),
UsageLimitSourcesUpdated(ServerConfigStreamUsageLimitSourcesUpdatedEvent) = Some("usageLimitSourcesUpdated"),
HostPressureUpdated(ServerConfigStreamHostPressureUpdatedEvent) = Some("hostPressureUpdated"),
DiscoveryUpdated(ServerConfigStreamDiscoveryUpdatedEvent) = Some("discoveryUpdated"),
CheckStampsUpdated(ServerConfigStreamCheckStampsUpdatedEvent) = Some("checkStampsUpdated"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamSnapshotEvent {
    pub version: lit::N1,
    pub r#type: lit::Snapshot,
    pub config: ServerConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamSnapshotUnchangedEvent {
    pub version: lit::N1,
    pub r#type: lit::SnapshotUnchanged,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub server_time: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub last_event_loop_stall: Option<ServerEventLoopStall>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_some_option_vec_server_provider_check_stamp"
    )]
    pub provider_check_stamps: Option<Vec<ServerProviderCheckStamp>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamKeybindingsUpdatedEvent {
    pub version: lit::N1,
    pub r#type: lit::KeybindingsUpdated,
    pub payload: ServerConfigKeybindingsUpdatedPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamProviderStatusesEvent {
    pub version: lit::N1,
    pub r#type: lit::ProviderStatuses,
    pub payload: ServerConfigProviderStatusesPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamProviderStatusDeltasEvent {
    pub version: lit::N1,
    pub r#type: lit::ProviderStatusDeltas,
    pub payload: ServerConfigProviderStatusDeltasPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamSettingsUpdatedEvent {
    pub version: lit::N1,
    pub r#type: lit::SettingsUpdated,
    pub payload: ServerConfigSettingsUpdatedPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamSettingsPatchedEvent {
    pub version: lit::N1,
    pub r#type: lit::SettingsPatched,
    pub payload: ServerSettingsWirePatch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamUsageLimitSourcesUpdatedEvent {
    pub version: lit::N1,
    pub r#type: lit::UsageLimitSourcesUpdated,
    pub payload: ServerConfigUsageLimitSourcesUpdatedPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigUsageLimitSourcesUpdatedPayload {
    #[serde(deserialize_with = "de_plain_vec_usage_limit_source_snapshot")]
    pub sources: Vec<UsageLimitSourceSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigStreamHostPressureUpdatedEvent {
    pub version: lit::N1,
    pub r#type: lit::HostPressureUpdated,
    pub payload: HostPressure,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfigUpdatedPayload {
    #[serde(deserialize_with = "de_plain_vec_server_config_issue")]
    pub issues: Vec<ServerConfigIssue>,
    #[serde(deserialize_with = "de_plain_vec_server_provider")]
    pub providers: Vec<ServerProvider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<ServerSettingsFullWire>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLifecycleLegacyThreadMigrationPayload {
    pub status: ServerLifecycleLegacyThreadMigrationPayloadStatus,
    #[serde(deserialize_with = "de_u64")]
    pub total_thread_count: u64,
}

string_enum! {
pub enum ServerLifecycleLegacyThreadMigrationPayloadStatus {
Running = "running",
Complete = "complete",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLifecycleReadyPayload {
    pub at: String,
    pub environment: ExecutionEnvironmentDescriptor,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub update_outcome: Option<ServerSelfUpdateOutcome>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSelfUpdateOutcome {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string")]
    pub from_version: String,
    #[serde(deserialize_with = "de_string")]
    pub target_version: String,
    pub status: ServerSelfUpdateOutcomeStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub reason: Option<String>,
}

string_enum! {
pub enum ServerSelfUpdateOutcomeStatus {
Committed = "committed",
RolledBack = "rolled-back",
Failed = "failed",
}
}

tagged_union! {
pub enum ServerLifecycleStreamEvent: "type" {
Welcome(Box<ServerLifecycleStreamWelcomeEvent>) = Some("welcome"),
Ready(Box<ServerLifecycleStreamReadyEvent>) = Some("ready"),
LegacyThreadMigration(ServerLifecycleStreamLegacyThreadMigrationEvent) = Some("legacyThreadMigration"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLifecycleStreamWelcomeEvent {
    pub version: lit::N1,
    #[serde(deserialize_with = "de_u64")]
    pub sequence: u64,
    pub r#type: lit::Welcome,
    pub payload: ServerLifecycleWelcomePayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLifecycleWelcomePayload {
    pub environment: ExecutionEnvironmentDescriptor,
    #[serde(deserialize_with = "de_string")]
    pub cwd: String,
    #[serde(deserialize_with = "de_string")]
    pub project_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_status: Option<ServerLifecycleWelcomePayloadBootstrapStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_project_created: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_thread_created: Option<bool>,
}

string_enum! {
pub enum ServerLifecycleWelcomePayloadBootstrapStatus {
Pending = "pending",
Complete = "complete",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLifecycleStreamReadyEvent {
    pub version: lit::N1,
    #[serde(deserialize_with = "de_u64")]
    pub sequence: u64,
    pub r#type: lit::Ready,
    pub payload: ServerLifecycleReadyPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLifecycleStreamLegacyThreadMigrationEvent {
    pub version: lit::N1,
    #[serde(deserialize_with = "de_u64")]
    pub sequence: u64,
    pub r#type: lit::LegacyThreadMigration,
    pub payload: ServerLifecycleLegacyThreadMigrationPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerNpmRelease {
    pub version: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64"
    )]
    pub database_migration: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerNpmReleaseError {
    #[serde(rename = "_tag")]
    pub tag: lit::ServerNpmReleaseError,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerNpmReleaseInput {
    #[serde(deserialize_with = "de_string_5")]
    pub spec: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPrepareTriageError {
    #[serde(rename = "_tag")]
    pub tag: lit::ServerPrepareTriageError,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPrepareTriageInput {
    pub client: AuthClientPresentationMetadata,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPrepareTriageResult {
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProcessDiagnosticsEntry {
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub start_time_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub ppid: u64,
    #[serde(deserialize_with = "de_effect_option_i64")]
    pub pgid: EffectOption<i64>,
    #[serde(deserialize_with = "de_string")]
    pub status: String,
    #[serde(serialize_with = "json::numbers")]
    pub cpu_percent: f64,
    #[serde(deserialize_with = "de_u64")]
    pub rss_bytes: u64,
    #[serde(deserialize_with = "de_string")]
    pub elapsed: String,
    #[serde(deserialize_with = "de_string")]
    pub command: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub name: Option<String>,
    #[serde(deserialize_with = "de_u64")]
    pub depth: u64,
    #[serde(deserialize_with = "de_vec_u64")]
    pub child_pids: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProcessDiagnosticsResult {
    #[serde(deserialize_with = "de_u64_2")]
    pub server_pid: u64,
    pub read_at: DateTimeUtc,
    #[serde(deserialize_with = "de_u64")]
    pub process_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub total_rss_bytes: u64,
    #[serde(serialize_with = "json::numbers")]
    pub total_cpu_percent: f64,
    pub processes: Vec<ServerProcessDiagnosticsEntry>,
    pub error: EffectOption<ServerProcessDiagnosticsResultError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProcessDiagnosticsResultError {
    #[serde(deserialize_with = "de_string")]
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProcessResourceHistoryBucket {
    pub started_at: DateTimeUtc,
    pub ended_at: DateTimeUtc,
    #[serde(serialize_with = "json::numbers")]
    pub avg_cpu_percent: f64,
    #[serde(serialize_with = "json::numbers")]
    pub max_cpu_percent: f64,
    #[serde(deserialize_with = "de_u64")]
    pub max_rss_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub max_process_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProcessResourceHistoryInput {
    #[serde(deserialize_with = "de_u64")]
    pub window_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub bucket_ms: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub since_timestamp: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProcessResourceHistoryResult {
    pub read_at: DateTimeUtc,
    #[serde(deserialize_with = "de_u64")]
    pub window_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub bucket_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub sample_interval_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub retained_sample_count: u64,
    #[serde(serialize_with = "json::numbers")]
    pub total_cpu_seconds_approx: f64,
    pub buckets: Vec<ServerProcessResourceHistoryBucket>,
    pub top_processes: Vec<ServerProcessResourceHistorySummary>,
    pub error: EffectOption<ServerProcessResourceHistoryResultError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incremental: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProcessResourceHistorySummary {
    #[serde(deserialize_with = "de_string")]
    pub process_key: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub ppid: u64,
    #[serde(deserialize_with = "de_string")]
    pub command: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub name: Option<String>,
    #[serde(deserialize_with = "de_u64")]
    pub depth: u64,
    pub is_server_root: bool,
    pub first_seen_at: DateTimeUtc,
    pub last_seen_at: DateTimeUtc,
    #[serde(serialize_with = "json::numbers")]
    pub current_cpu_percent: f64,
    #[serde(serialize_with = "json::numbers")]
    pub avg_cpu_percent: f64,
    #[serde(serialize_with = "json::numbers")]
    pub max_cpu_percent: f64,
    #[serde(serialize_with = "json::numbers")]
    pub cpu_seconds_approx: f64,
    #[serde(deserialize_with = "de_u64")]
    pub current_rss_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub max_rss_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub sample_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProcessResourceHistoryResultError {
    pub failure_tag: ServerProcessResourceHistoryFailureTag,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderUpdateError {
    #[serde(rename = "_tag")]
    pub tag: lit::ServerProviderUpdateError,
    pub provider: ProviderDriverKind,
    #[serde(deserialize_with = "de_string")]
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
pub struct ServerProviderUpdateInput {
    pub provider: ProviderDriverKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub target_version: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub instance_id: Option<ProviderInstanceId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProviderUpdatedPayload {
    #[serde(deserialize_with = "de_plain_vec_server_provider")]
    pub providers: Vec<ServerProvider>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerRemoveKeybindingInput {
    #[serde(deserialize_with = "de_string_6")]
    pub key: String,
    pub command: KeybindingCommand,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_7"
    )]
    pub when: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub overrides_only: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub keybindings_defaults_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerRemoveKeybindingResult {
    #[serde(deserialize_with = "de_vec_resolved_keybinding_rule")]
    pub keybindings: Vec<ResolvedKeybindingRule>,
    #[serde(deserialize_with = "de_plain_vec_server_config_issue")]
    pub issues: Vec<ServerConfigIssue>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub overrides_only: Option<lit::True>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSelfUpdateError {
    #[serde(rename = "_tag")]
    pub tag: lit::ServerSelfUpdateError,
    #[serde(deserialize_with = "de_string")]
    pub reason: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub track_mismatch: Option<ServerSelfUpdateErrorTrackMismatch>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSelfUpdateErrorTrackMismatch {
    pub build_channel: DesktopUpdateChannelSchema,
    pub saved_channel: DesktopUpdateChannelSchema,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSelfUpdateInput {
    #[serde(deserialize_with = "de_string")]
    pub target_version: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub channel: Option<DesktopUpdateChannelSchema>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_i64"
    )]
    pub target_database_migration: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub stage_only: Option<bool>,
}

tagged_union! {
pub enum ServerSelfUpdateProgressEvent: "type" {
Progress(ServerSelfUpdateProgressEventProgress) = Some("progress"),
Complete(ServerSelfUpdateProgressEventComplete) = Some("complete"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSelfUpdateProgressEventProgress {
    pub r#type: lit::Progress,
    pub stage: ServerSelfUpdateProgressStage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSelfUpdateProgressEventComplete {
    pub r#type: lit::Complete,
    pub result: ServerSelfUpdateResult,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSelfUpdateResult {
    #[serde(deserialize_with = "de_string")]
    pub target_version: String,
    pub method: ServerSelfUpdateMethod,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub update_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub desktop_update_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSignalProcessInput {
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub start_time_ms: u64,
    pub signal: ServerProcessSignal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSignalProcessResult {
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    pub signal: ServerProcessSignal,
    pub signaled: bool,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub message: EffectOption<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStartupStatus {
    pub status: lit::Starting,
    #[serde(deserialize_with = "de::required")]
    pub migration: Option<DatabaseMigrationProgress>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTraceDiagnosticsFailureSummary {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string")]
    pub cause: String,
    #[serde(deserialize_with = "de_u64")]
    pub count: u64,
    pub last_seen_at: DateTimeUtc,
    #[serde(deserialize_with = "de_string")]
    pub trace_id: String,
    #[serde(deserialize_with = "de_string")]
    pub span_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTraceDiagnosticsLogEvent {
    #[serde(deserialize_with = "de_string")]
    pub span_name: String,
    #[serde(deserialize_with = "de_string")]
    pub level: String,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    pub seen_at: DateTimeUtc,
    #[serde(deserialize_with = "de_string")]
    pub trace_id: String,
    #[serde(deserialize_with = "de_string")]
    pub span_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTraceDiagnosticsRecentFailure {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_string")]
    pub cause: String,
    #[serde(serialize_with = "json::numbers")]
    pub duration_ms: f64,
    pub ended_at: DateTimeUtc,
    #[serde(deserialize_with = "de_string")]
    pub trace_id: String,
    #[serde(deserialize_with = "de_string")]
    pub span_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTraceDiagnosticsResult {
    #[serde(deserialize_with = "de_string")]
    pub trace_file_path: String,
    #[serde(deserialize_with = "de_vec_string")]
    pub scanned_file_paths: Vec<String>,
    pub read_at: DateTimeUtc,
    #[serde(deserialize_with = "de_u64")]
    pub record_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub parse_error_count: u64,
    pub first_span_at: EffectOption<DateTimeUtc>,
    pub last_span_at: EffectOption<DateTimeUtc>,
    #[serde(deserialize_with = "de_u64")]
    pub failure_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub interruption_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub slow_span_threshold_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub slow_span_count: u64,
    #[serde(deserialize_with = "de_index_map_string_u64")]
    pub log_level_counts: IndexMap<String, u64>,
    pub top_spans_by_count: Vec<ServerTraceDiagnosticsSpanSummary>,
    pub slowest_spans: Vec<ServerTraceDiagnosticsSpanOccurrence>,
    pub common_failures: Vec<ServerTraceDiagnosticsFailureSummary>,
    pub latest_failures: Vec<ServerTraceDiagnosticsRecentFailure>,
    pub latest_warning_and_error_logs: Vec<ServerTraceDiagnosticsLogEvent>,
    pub partial_failure: EffectOption<bool>,
    pub error: EffectOption<ServerTraceDiagnosticsResultError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTraceDiagnosticsSpanSummary {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(deserialize_with = "de_u64")]
    pub count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub failure_count: u64,
    #[serde(serialize_with = "json::numbers")]
    pub total_duration_ms: f64,
    #[serde(serialize_with = "json::numbers")]
    pub average_duration_ms: f64,
    #[serde(serialize_with = "json::numbers")]
    pub max_duration_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTraceDiagnosticsSpanOccurrence {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(serialize_with = "json::numbers")]
    pub duration_ms: f64,
    pub ended_at: DateTimeUtc,
    #[serde(deserialize_with = "de_string")]
    pub trace_id: String,
    #[serde(deserialize_with = "de_string")]
    pub span_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerTraceDiagnosticsResultError {
    pub kind: ServerTraceDiagnosticsErrorKind,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerUpsertKeybindingInput {
    #[serde(deserialize_with = "de_string_6")]
    pub key: String,
    pub command: KeybindingCommand,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_7"
    )]
    pub when: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace: Option<ServerUpsertKeybindingInputReplace>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub overrides_only: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub keybindings_defaults_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerUpsertKeybindingInputReplace {
    #[serde(deserialize_with = "de_string_6")]
    pub key: String,
    pub command: KeybindingCommand,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_7"
    )]
    pub when: Option<String>,
}

pub type ServerUpsertKeybindingResult = ServerRemoveKeybindingResult;

pub type EnvironmentThemeColor = String;

pub type EnvironmentThemeId = String;

pub type ServerProviders = Vec<ServerProvider>;

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_resolved_keybinding_rule(v: &mut [ResolvedKeybindingRule]) -> check::Checked {
    check::max_items(v.len(), 256)?;
    Ok(())
}

fn de_vec_resolved_keybinding_rule<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ResolvedKeybindingRule>, D::Error> {
    let mut value = <de::Readable<ResolvedKeybindingRule>>::deserialize(d)?.0;
    check_vec_resolved_keybinding_rule(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_plain_vec_server_config_issue<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ServerConfigIssue>, D::Error> {
    Ok(<de::Readable<ServerConfigIssue>>::deserialize(d)?.0)
}

fn de_plain_vec_server_provider<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ServerProvider>, D::Error> {
    Ok(<de::Readable<ServerProvider>>::deserialize(d)?.0)
}

fn de_plain_vec_editor_id<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<EditorId>, D::Error> {
    Ok(<de::Readable<EditorId>>::deserialize(d)?.0)
}

fn de_some_option_vec_remote_open_target<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<RemoteOpenTarget>>, D::Error> {
    Ok(de::some::<D, de::Readable<RemoteOpenTarget>>(d)?.map(|v| v.0))
}

fn de_some_option_vec_server_direct_endpoint<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ServerDirectEndpoint>>, D::Error> {
    Ok(de::some::<D, de::Readable<ServerDirectEndpoint>>(d)?.map(|v| v.0))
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

fn de_plain_opt_option_vec_usage_limit_source_snapshot<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<UsageLimitSourceSnapshot>>, D::Error> {
    Ok(<Option<de::Readable<UsageLimitSourceSnapshot>>>::deserialize(d)?.map(|v| v.0))
}

fn check_option_index_map_string_vec_provider_opt(
    v: &mut Option<IndexMap<String, Vec<ProviderOptionDescriptor>>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::map_keys(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_index_map_string_vec_provider_opt<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, Vec<ProviderOptionDescriptor>>>, D::Error> {
    let mut value = de::some::<D, IndexMap<String, de::Readable<ProviderOptionDescriptor>>>(d)?
        .map(|v| v.into_iter().map(|(k, v)| (k, v.0)).collect());
    check_option_index_map_string_vec_provider_opt(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_compact_server_config(v: &CompactServerConfig) -> check::Checked {
    custom::settings_present(v.settings.is_some() || v.sparse_settings.is_some())?;
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_plain_opt_option_vec_runtime_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<RuntimeMode>>, D::Error> {
    Ok(<Option<de::Readable<RuntimeMode>>>::deserialize(d)?.map(|v| v.0))
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_string(v: &mut Option<Option<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::text(x1, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_option_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_vec_server_provider_slash_command<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ServerProviderSlashCommand>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_vec_server_provider_skill<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ServerProviderSkill>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(2048)])?;
    }
    Ok(())
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        for x1 in x0.iter_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank])?;
        }
    }
    Ok(())
}

fn de_option_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = <Option<Vec<String>>>::deserialize(d)?;
    check_option_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(10000)])?;
    }
    Ok(())
}

fn de_option_string_3_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::required(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Custom(custom::theme_id)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(48)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Pattern("^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6})$")])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_index_map_string_string(
    v: &mut Option<IndexMap<String, String>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::retain_keys(x0, &[Rule::Pattern("^[a-zA-Z][a-zA-Z0-9]{0,63}$")]);
        for x1 in x0.values_mut() {
            check::text(x1, &[Rule::Trim, Rule::NonBlank, Rule::Max(64)])?;
        }
    }
    Ok(())
}

fn de_option_index_map_string_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, String>>, D::Error> {
    let mut value = <Option<IndexMap<String, String>>>::deserialize(d)?;
    check_option_index_map_string_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_5(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(100000)])?;
    }
    Ok(())
}

fn de_option_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_6(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(64)])?;
    }
    Ok(())
}

fn de_option_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_3(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Gt(0.0)])?;
    Ok(())
}

fn de_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Pattern("(?i)^https?://[^\\n\\r\\x{2028}\\x{2029}]"),
        ],
    )?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_plain_vec_provider_runtime_mode_limit<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ProviderRuntimeModeLimit>, D::Error> {
    Ok(<de::Readable<ProviderRuntimeModeLimit>>::deserialize(d)?.0)
}

fn de_some_option_vec_server_provider_check_stamp<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ServerProviderCheckStamp>>, D::Error> {
    Ok(de::some::<D, de::Readable<ServerProviderCheckStamp>>(d)?.map(|v| v.0))
}

fn de_some_option_vec_usage_limit_source_check_stam<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<UsageLimitSourceCheckStamp>>, D::Error> {
    Ok(de::some::<D, de::Readable<UsageLimitSourceCheckStamp>>(d)?.map(|v| v.0))
}

fn de_some_option_vec_editor_id<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<EditorId>>, D::Error> {
    Ok(de::some::<D, de::Readable<EditorId>>(d)?.map(|v| v.0))
}

fn de_plain_vec_server_provider_delta<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ServerProviderDelta>, D::Error> {
    Ok(<de::Readable<ServerProviderDelta>>::deserialize(d)?.0)
}

fn de_plain_vec_usage_limit_source_snapshot<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<UsageLimitSourceSnapshot>, D::Error> {
    Ok(<de::Readable<UsageLimitSourceSnapshot>>::deserialize(d)?.0)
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

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Max(64),
            Rule::Pattern("^(?:latest|nightly|[0-9]+\\.[0-9]+\\.[0-9]+(?:-[0-9A-Za-z.-]+)?)$"),
        ],
    )?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_effect_option_i64(v: &mut EffectOption<i64>) -> check::Checked {
    if let Some(x0) = v.0.as_mut() {
        check::int(*x0, &[Rule::SafeInt])?;
    }
    Ok(())
}

fn de_effect_option_i64<'de, D: Deserializer<'de>>(d: D) -> Result<EffectOption<i64>, D::Error> {
    let mut value = <EffectOption<i64>>::deserialize(d)?;
    check_effect_option_i64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_u64(v: &mut [u64]) -> check::Checked {
    for x0 in v.iter_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    }
    Ok(())
}

fn de_vec_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u64>, D::Error> {
    let mut value = <Vec<u64>>::deserialize(d)?;
    check_vec_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::Min(1), Rule::Max(64)])?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_7(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::Min(1), Rule::Max(256)])?;
    }
    Ok(())
}

fn de_option_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_effect_option_string(v: &mut EffectOption<String>) -> check::Checked {
    if let Some(x0) = v.0.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_effect_option_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<EffectOption<String>, D::Error> {
    let mut value = <EffectOption<String>>::deserialize(d)?;
    check_effect_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_string(v: &mut [String]) -> check::Checked {
    for x0 in v.iter_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_index_map_string_u64(v: &mut IndexMap<String, u64>) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank])?;
    for x0 in v.values_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_index_map_string_u64<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, u64>, D::Error> {
    let mut value = <IndexMap<String, u64>>::deserialize(d)?;
    check_index_map_string_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
