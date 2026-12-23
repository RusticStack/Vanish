//! Types of `packages/contracts/src/settings.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::json;
use crate::lit;
use crate::wire;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum AntigravityAuthMethod {
OauthPersonal = "oauth-personal",
OauthBusiness = "oauth-business",
GeminiApiKey = "gemini-api-key",
AgentPlatform = "agent-platform",
}
}

string_enum! {
pub enum BackgroundActivityProfile {
Balanced = "balanced",
Performance = "performance",
BatterySaver = "battery-saver",
}
}

string_enum! {
pub enum BackgroundActivityProfileSelection {
Balanced = "balanced",
Performance = "performance",
BatterySaver = "battery-saver",
Custom = "custom",
}
}

string_enum! {
pub enum BranchNamingMode {
Static = "static",
Semantic = "semantic",
Custom = "custom",
}
}

string_enum! {
pub enum BrowserLinkTarget {
System = "system",
App = "app",
}
}

string_enum! {
pub enum BrowserSearchEngine {
Duckduckgo = "duckduckgo",
Google = "google",
Bing = "bing",
Brave = "brave",
Kagi = "kagi",
Ecosia = "ecosia",
Custom = "custom",
}
}

string_enum! {
pub enum ChatWidth {
Comfortable = "comfortable",
Wide = "wide",
Full = "full",
}
}

string_enum! {
pub enum DefaultAppearancePreference {
Empty = "",
Light = "light",
Dark = "dark",
System = "system",
}
}

string_enum! {
pub enum DiffColorScheme {
RedGreen = "red-green",
BlueOrange = "blue-orange",
}
}

string_enum! {
pub enum DiffLayout {
Stacked = "stacked",
Split = "split",
}
}

string_enum! {
pub enum EffortDisplay {
Label = "label",
Bars = "bars",
}
}

string_enum! {
pub enum EnvironmentIdentificationMode {
Artwork = "artwork",
NightlyArtwork = "nightly-artwork",
DevArtwork = "dev-artwork",
Pill = "pill",
None = "none",
}
}

string_enum! {
pub enum HtmlPreviewWidth {
Chat = "chat",
Wide = "wide",
Full = "full",
}
}

string_enum! {
pub enum IdleCompactionMode {
OnReturn = "onReturn",
BeforeCacheExpires = "beforeCacheExpires",
Off = "off",
}
}

string_enum! {
pub enum NotificationMode {
Off = "off",
Notifications = "notifications",
Sound = "sound",
NotificationsAndSound = "notifications-and-sound",
}
}

string_enum! {
pub enum QuitConfirmationMode {
Direct = "direct",
Hold = "hold",
DoubleClick = "double-click",
}
}

string_enum! {
pub enum ResponseStreamingMode {
Turn = "turn",
Paragraph = "paragraph",
}
}

string_enum! {
pub enum ScreenReaderAnnouncements {
Status = "status",
Messages = "messages",
Everything = "everything",
}
}

string_enum! {
pub enum ServerSettingsOperation {
Normalize = "normalize",
CheckExists = "check-exists",
CreateProviderInstance = "create-provider-instance",
ReadFile = "read-file",
ReadProviderHistory = "read-provider-history",
ReadProjectSettings = "read-project-settings",
ReadSecret = "read-secret",
RemoveSecret = "remove-secret",
RemoveStaleSecret = "remove-stale-secret",
WriteSecret = "write-secret",
WriteSecretProvider = "write-secret-provider",
WriteFile = "write-file",
PrepareDirectory = "prepare-directory",
WriteManagedSetting = "write-managed-setting",
UseDisallowedProvider = "use-disallowed-provider",
}
}

string_enum! {
pub enum SideThreadOpenTarget {
Panel = "panel",
Main = "main",
}
}

string_enum! {
pub enum SidebarProjectGroupingMode {
Repository = "repository",
RepositoryPath = "repository_path",
Separate = "separate",
}
}

string_enum! {
pub enum SidebarProjectSortOrder {
UpdatedAt = "updated_at",
CreatedAt = "created_at",
Manual = "manual",
}
}

string_enum! {
pub enum SidebarThreadSortOrder {
UpdatedAt = "updated_at",
CreatedAt = "created_at",
}
}

string_enum! {
pub enum SnapShotModifier {
Shift = "shift",
Meta = "meta",
Control = "control",
Alt = "alt",
}
}

string_enum! {
pub enum SnapShotSound {
SoftPop = "soft-pop",
CameraShutter = "camera-shutter",
}
}

string_enum! {
pub enum SnoozePresetDay {
Today = "today",
Tomorrow = "tomorrow",
Monday = "monday",
Tuesday = "tuesday",
Wednesday = "wednesday",
Thursday = "thursday",
Friday = "friday",
Saturday = "saturday",
Sunday = "sunday",
}
}

string_enum! {
pub enum SourceControlWritingStyleMode {
RepoConventions = "repo_conventions",
ConventionalCommits = "conventional_commits",
Custom = "custom",
}
}

string_enum! {
pub enum TextGeneratorKind {
OpenaiCompatible = "openaiCompatible",
Anthropic = "anthropic",
}
}

string_enum! {
pub enum TimestampFormat {
Locale = "locale",
N12Hour = "12-hour",
N24Hour = "24-hour",
}
}

string_enum! {
pub enum ToolCallVisibility {
ShowAll = "showAll",
HideSuccessful = "hideSuccessful",
HideAll = "hideAll",
Zen = "zen",
}
}

string_enum! {
pub enum WorktreeKeepWhen {
AnyLocalFiles = "any-local-files",
UncommittedChanges = "uncommitted-changes",
TrackedChanges = "tracked-changes",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsFullWire {
    #[serde(default)]
    pub favorites: Option<Vec<ModelFavorite>>,
    #[serde(default)]
    pub provider_model_preferences:
        Option<IndexMap<ProviderInstanceId, ServerSettingsFullWireProviderModelPreferencesValue>>,
    #[serde(default)]
    pub worktree_cleanup: Option<ServerSettingsFullWireWorktreeCleanup>,
    #[serde(
        default = "default_server_settings_full_wire_storage_cleanup",
        deserialize_with = "de_null_default_storage_cleanup_settings"
    )]
    pub storage_cleanup: StorageCleanupSettings,
    #[serde(default, deserialize_with = "de_string")]
    pub worktrees_directory: String,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub fast_worktree_checkout: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub delete_old_tool_calls: bool,
    #[serde(default, deserialize_with = "de_vec_string")]
    pub previous_worktrees_directories: Vec<String>,
    #[serde(
        default = "default_server_settings_full_wire_response_streaming_mode",
        deserialize_with = "de_null_default_response_streaming_mode"
    )]
    pub response_streaming_mode: ResponseStreamingMode,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enable_provider_update_checks: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub auto_update_providers: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub continue_threads_after_server_update: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub keep_awake_while_agents_work: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enable_agent_browser_access: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enable_preview_tunnel: bool,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_bool"
    )]
    pub project_agent_browser_access_overrides: IndexMap<ProjectId, bool>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub default_auto_pull: bool,
    #[serde(default, deserialize_with = "de_null_default_vec_project_script")]
    pub default_project_scripts: Vec<ProjectScript>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_option_vec_project_"
    )]
    pub project_script_overrides: IndexMap<ProjectId, Option<Vec<ProjectScript>>>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_bool"
    )]
    pub project_auto_pull_overrides: IndexMap<ProjectId, bool>,
    #[serde(default)]
    pub default_model_selection: Option<ModelSelection>,
    #[serde(default)]
    pub fallback_model_selection: Option<ModelSelection>,
    #[serde(
        default = "default_server_settings_full_wire_default_runtime_mode",
        deserialize_with = "de_null_default_runtime_mode"
    )]
    pub default_runtime_mode: RuntimeMode,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_server_settings_ful"
    )]
    pub project_settings_overrides:
        IndexMap<ProjectId, ServerSettingsFullWireProjectSettingsOverridesValue>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub project_settings_folded: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub enable_agent_device_access: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub enable_device_support: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub device_onboarding_completed: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub github_star_prompt_dismissed: bool,
    #[serde(default, deserialize_with = "de_vec_ssh_device_host_config")]
    pub device_hosts: Vec<SshDeviceHostConfig>,
    #[serde(default, deserialize_with = "de_vec_eas_device_host_config")]
    pub eas_device_hosts: Vec<EasDeviceHostConfig>,
    #[serde(default, deserialize_with = "de_vec_simlock_device_host_config")]
    pub simlock_device_hosts: Vec<SimlockDeviceHostConfig>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub simlock_device_hosts_enabled: bool,
    #[serde(
        default = "default_server_settings_full_wire_sidebar_auto_settle_after_days",
        deserialize_with = "de_option_f64",
        serialize_with = "json::numbers"
    )]
    pub sidebar_auto_settle_after_days: Option<f64>,
    #[serde(
        default = "default_server_settings_full_wire_compact_idle_threads",
        deserialize_with = "de_null_default_server_settings_full_wire_compact_idle_t"
    )]
    pub compact_idle_threads: ServerSettingsFullWireCompactIdleThreads,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub idle_compaction: Option<IdleCompactionMode>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub snooze_limited_threads: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub auto_resume_limited_threads: bool,
    #[serde(
        default = "default_server_settings_full_wire_snooze_presets",
        deserialize_with = "de_vec_snooze_preset_setting"
    )]
    pub snooze_presets: Vec<SnoozePresetSetting>,
    #[serde(default, deserialize_with = "de_null_default_vec_string")]
    pub hidden_thread_tags: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub hide_tagged_threads: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub thread_groups_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub workflows_enabled: bool,
    #[serde(
        default = "default_server_settings_full_wire_workflow_skipped_runs_kept",
        deserialize_with = "de_u64"
    )]
    pub workflow_skipped_runs_kept: u64,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub prompt_suggestions_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub background_compaction_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub mcp_gateway_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub eager_mcp_servers: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub dismissed_mcp_sign_ins: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub disabled_agent_mcp_servers: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub sidebar_auto_settle_keep_pull_requests: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub sidebar_auto_settle_on_merge: bool,
    #[serde(
        default = "default_server_settings_full_wire_background_activity",
        deserialize_with = "de_null_default_background_activity_settings"
    )]
    pub background_activity: BackgroundActivitySettings,
    #[serde(
        default = "default_server_settings_full_wire_automatic_git_fetch_interval",
        deserialize_with = "de_null_default_duration_millis"
    )]
    pub automatic_git_fetch_interval: DurationMillis,
    #[serde(
        default = "default_server_settings_full_wire_provider_health_refresh_interval",
        deserialize_with = "de_null_default_duration_millis_2"
    )]
    pub provider_health_refresh_interval: DurationMillis,
    #[serde(
        default = "default_server_settings_full_wire_background_activity_profile",
        deserialize_with = "de_null_default_background_activity_profile"
    )]
    pub background_activity_profile: BackgroundActivityProfile,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_theme: String,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_theme_set_at: String,
    #[serde(
        default = "default_server_settings_full_wire_default_appearance",
        deserialize_with = "de_null_default_default_appearance_preference"
    )]
    pub default_appearance: DefaultAppearancePreference,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_appearance_set_at: String,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_string_vec_string"
    )]
    pub default_sidebar_row_layout: IndexMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_sidebar_row_layout_set_at: String,
    #[serde(
        default,
        deserialize_with = "de_lenient_option_environment_machine_kind"
    )]
    pub environment_icon: Option<EnvironmentMachineKind>,
    #[serde(default, deserialize_with = "de_string_3")]
    pub environment_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_thread_env_mode"
    )]
    pub default_thread_env_mode: Option<ThreadEnvMode>,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub new_worktrees_start_from_origin: bool,
    #[serde(default, deserialize_with = "de_lenient_option_worktree_submodules")]
    pub worktree_submodules: Option<WorktreeSubmodules>,
    #[serde(default, deserialize_with = "de_string")]
    pub add_project_base_directory: String,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub ghq_clone_layout: bool,
    #[serde(
        default = "default_server_settings_full_wire_text_generation_model_selection",
        deserialize_with = "de_null_default_model_selection"
    )]
    pub text_generation_model_selection: ModelSelection,
    #[serde(default, deserialize_with = "de_string")]
    pub thread_title_instructions: String,
    #[serde(
        default = "default_server_settings_full_wire_branch_naming_mode",
        deserialize_with = "de_null_default_branch_naming_mode"
    )]
    pub branch_naming_mode: BranchNamingMode,
    #[serde(
        default = "default_server_settings_full_wire_branch_name_prefix",
        deserialize_with = "de_string_4"
    )]
    pub branch_name_prefix: String,
    #[serde(default, deserialize_with = "de_string")]
    pub branch_name_instructions: String,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub remove_agent_credits_on_merge: bool,
    #[serde(
        default = "default_server_settings_full_wire_source_control_writing_style",
        deserialize_with = "de_null_default_source_control_writing_style_settings"
    )]
    pub source_control_writing_style: SourceControlWritingStyleSettings,
    #[serde(default)]
    pub source_control_writer_model_selection: Option<ModelSelection>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub review_guides_enabled: bool,
    #[serde(default)]
    pub review_guide_model_selection: Option<ModelSelection>,
    #[serde(default, deserialize_with = "de_string")]
    pub review_guide_instructions: String,
    #[serde(default)]
    pub pull_request_merge_method: Option<PullRequestMergeMethod>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_provider_instance_id_provider_"
    )]
    pub provider_instances: IndexMap<ProviderInstanceId, ProviderInstanceConfig>,
    #[serde(
        default = "default_server_settings_full_wire_observability",
        deserialize_with = "de_null_default_observability_settings"
    )]
    pub observability: ObservabilitySettings,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_string_index_map_string_value"
    )]
    pub source_control_hosts: IndexMap<String, IndexMap<String, Value>>,
    #[serde(default, deserialize_with = "de_null_default_index_map_string_bool")]
    pub offered_source_control_providers: IndexMap<String, bool>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_usage_limit_source_id_usage_li"
    )]
    pub usage_limit_sources: IndexMap<UsageLimitSourceId, UsageLimitSourceConfig>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_provider_instance_id_text_gene"
    )]
    pub text_generators: IndexMap<ProviderInstanceId, TextGeneratorConfig>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_secret_provider_id_secret_prov"
    )]
    pub secret_providers: IndexMap<SecretProviderId, SecretProviderConfig>,
    #[serde(
        default = "default_server_settings_full_wire_usage_history_retention_days",
        deserialize_with = "de_null_default_server_settings_full_wire_usage_history_"
    )]
    pub usage_history_retention_days: ServerSettingsFullWireUsageHistoryRetentionDays,
    #[serde(
        default,
        deserialize_with = "de_index_map_string_usage_model_price_overr"
    )]
    pub usage_price_overrides: IndexMap<String, UsageModelPriceOverride>,
    #[serde(default, deserialize_with = "de_index_map_string_string")]
    pub usage_model_aliases: IndexMap<String, String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_usage_model_filter"
    )]
    pub usage_model_filter: Option<UsageModelFilter>,
    #[serde(default, deserialize_with = "de_index_map_string_mcp_server_config")]
    pub mcp_servers: IndexMap<String, McpServerConfig>,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_codex_mcp_tool_approval"
    )]
    pub codex_mcp_tool_approvals: Vec<CodexMcpToolApproval>,
    #[serde(default, deserialize_with = "de_vec_string_2")]
    pub disabled_skills: Vec<String>,
}
impl Default for ServerSettingsFullWire {
    fn default() -> Self {
        Self {
            favorites: None,
            provider_model_preferences: None,
            worktree_cleanup: None,
            storage_cleanup: StorageCleanupSettings {
                worktree_keep_when: WorktreeKeepWhen::UncommittedChanges,
                worktree_after_days: None,
                worktree_settled_after_days: None,
                worktree_on_merge: false,
                worktree_on_delete: false,
                worktree_unchanged: false,
                browser_artifacts_after_days: None,
                logs_after_days: None,
            },
            worktrees_directory: String::new(),
            fast_worktree_checkout: false,
            delete_old_tool_calls: false,
            previous_worktrees_directories: Vec::new(),
            response_streaming_mode: ResponseStreamingMode::Paragraph,
            enable_provider_update_checks: true,
            auto_update_providers: false,
            continue_threads_after_server_update: true,
            keep_awake_while_agents_work: true,
            enable_agent_browser_access: true,
            enable_preview_tunnel: true,
            project_agent_browser_access_overrides: IndexMap::new(),
            default_auto_pull: false,
            default_project_scripts: Vec::new(),
            project_script_overrides: IndexMap::new(),
            project_auto_pull_overrides: IndexMap::new(),
            default_model_selection: None,
            fallback_model_selection: None,
            default_runtime_mode: RuntimeMode::FullAccess,
            project_settings_overrides: IndexMap::new(),
            project_settings_folded: false,
            enable_agent_device_access: false,
            enable_device_support: false,
            device_onboarding_completed: false,
            github_star_prompt_dismissed: false,
            device_hosts: Vec::new(),
            eas_device_hosts: Vec::new(),
            simlock_device_hosts: Vec::new(),
            simlock_device_hosts_enabled: false,
            sidebar_auto_settle_after_days: Some(7.0),
            compact_idle_threads: ServerSettingsFullWireCompactIdleThreads::Flag(false),
            idle_compaction: None,
            snooze_limited_threads: false,
            auto_resume_limited_threads: false,
            snooze_presets: vec![
                SnoozePresetSetting::After(SnoozePresetSettingAfter {
                    kind: lit::After,
                    minutes: 60,
                }),
                SnoozePresetSetting::After(SnoozePresetSettingAfter {
                    kind: lit::After,
                    minutes: 180,
                }),
                SnoozePresetSetting::At(SnoozePresetSettingAt {
                    kind: lit::At,
                    day: SnoozePresetDay::Today,
                    time: "18:00".to_owned(),
                }),
                SnoozePresetSetting::At(SnoozePresetSettingAt {
                    kind: lit::At,
                    day: SnoozePresetDay::Tomorrow,
                    time: "09:00".to_owned(),
                }),
                SnoozePresetSetting::At(SnoozePresetSettingAt {
                    kind: lit::At,
                    day: SnoozePresetDay::Monday,
                    time: "09:00".to_owned(),
                }),
            ],
            hidden_thread_tags: Vec::new(),
            hide_tagged_threads: false,
            thread_groups_enabled: false,
            workflows_enabled: false,
            workflow_skipped_runs_kept: 500,
            prompt_suggestions_enabled: false,
            background_compaction_enabled: false,
            mcp_gateway_enabled: false,
            eager_mcp_servers: Vec::new(),
            dismissed_mcp_sign_ins: Vec::new(),
            disabled_agent_mcp_servers: Vec::new(),
            sidebar_auto_settle_keep_pull_requests: false,
            sidebar_auto_settle_on_merge: true,
            background_activity: BackgroundActivitySettings {
                schema_version: lit::N1,
                profile: BackgroundActivityProfileSelection::Balanced,
                base_profile: None,
                overrides: BackgroundActivityOverrides {
                    automatic_git_fetch_interval: None,
                    provider_health_refresh_interval: None,
                    host_power_monitor_active_interval: None,
                    host_power_monitor_idle_interval: None,
                    pause_when_host_locked: None,
                    pause_when_host_low_power: None,
                    pause_when_client_low_power: None,
                    pause_when_on_battery: None,
                },
            },
            automatic_git_fetch_interval: DurationMillis::from_millis(30000.0),
            provider_health_refresh_interval: DurationMillis::from_millis(300000.0),
            background_activity_profile: BackgroundActivityProfile::Balanced,
            default_theme: String::new(),
            default_theme_set_at: String::new(),
            default_appearance: DefaultAppearancePreference::Empty,
            default_appearance_set_at: String::new(),
            default_sidebar_row_layout: IndexMap::new(),
            default_sidebar_row_layout_set_at: String::new(),
            environment_icon: None,
            environment_name: String::new(),
            default_thread_env_mode: None,
            new_worktrees_start_from_origin: true,
            worktree_submodules: None,
            add_project_base_directory: String::new(),
            ghq_clone_layout: false,
            text_generation_model_selection: ModelSelection {
                instance_id: ProviderInstanceId::trusted("codex"),
                model: "gpt-6-luna".to_owned(),
                options: Some(ProviderOptionSelections(vec![ProviderOptionSelection {
                    id: "reasoningEffort".to_owned(),
                    value: ProviderOptionSelectionValue::Text("low".to_owned()),
                }])),
            },
            thread_title_instructions: String::new(),
            branch_naming_mode: BranchNamingMode::Static,
            branch_name_prefix: "t3".to_owned(),
            branch_name_instructions: String::new(),
            remove_agent_credits_on_merge: false,
            source_control_writing_style: SourceControlWritingStyleSettings {
                mode: SourceControlWritingStyleMode::RepoConventions,
                custom_instructions: String::new(),
                follow_change_request_templates: true,
            },
            source_control_writer_model_selection: None,
            review_guides_enabled: false,
            review_guide_model_selection: None,
            review_guide_instructions: String::new(),
            pull_request_merge_method: None,
            provider_instances: IndexMap::new(),
            observability: ObservabilitySettings {
                otlp_traces_url: String::new(),
                otlp_metrics_url: String::new(),
                otlp_logs_url: String::new(),
            },
            source_control_hosts: IndexMap::new(),
            offered_source_control_providers: IndexMap::new(),
            usage_limit_sources: IndexMap::new(),
            text_generators: IndexMap::new(),
            secret_providers: IndexMap::new(),
            usage_history_retention_days: ServerSettingsFullWireUsageHistoryRetentionDays::Number(
                92,
            ),
            usage_price_overrides: IndexMap::new(),
            usage_model_aliases: IndexMap::new(),
            usage_model_filter: None,
            mcp_servers: IndexMap::new(),
            codex_mcp_tool_approvals: Vec::new(),
            disabled_skills: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFavorite {
    pub provider: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_4_2")]
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsFullWireProviderModelPreferencesValue {
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub hidden_models: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub model_order: Vec<String>,
}

tagged_union! {
pub enum ServerSettingsFullWireWorktreeCleanup: "mode" {
Off(ServerSettingsFullWireWorktreeCleanupOff) = Some("off"),
Custom(ServerSettingsFullWireWorktreeCleanupCustom) = Some("custom"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsFullWireWorktreeCleanupOff {
    pub mode: lit::Off,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsFullWireWorktreeCleanupCustom {
    pub mode: lit::Custom,
    pub rules: WorktreeCleanupRules,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeCleanupRules {
    #[serde(
        default = "default_worktree_cleanup_rules_worktree_keep_when",
        deserialize_with = "de_null_default_worktree_keep_when"
    )]
    pub worktree_keep_when: WorktreeKeepWhen,
    #[serde(deserialize_with = "de_option_u64")]
    pub worktree_after_days: Option<u64>,
    #[serde(default, deserialize_with = "de_option_u64_2")]
    pub worktree_settled_after_days: Option<u64>,
    pub worktree_on_merge: bool,
    pub worktree_on_delete: bool,
    pub worktree_unchanged: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCleanupSettings {
    #[serde(
        default = "default_worktree_cleanup_rules_worktree_keep_when",
        deserialize_with = "de_null_default_worktree_keep_when"
    )]
    pub worktree_keep_when: WorktreeKeepWhen,
    #[serde(default, deserialize_with = "de_option_u64_3")]
    pub worktree_after_days: Option<u64>,
    #[serde(default, deserialize_with = "de_option_u64_2")]
    pub worktree_settled_after_days: Option<u64>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub worktree_on_merge: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub worktree_on_delete: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub worktree_unchanged: bool,
    #[serde(default, deserialize_with = "de_option_u64_3")]
    pub browser_artifacts_after_days: Option<u64>,
    #[serde(default, deserialize_with = "de_option_u64_3")]
    pub logs_after_days: Option<u64>,
}
impl Default for StorageCleanupSettings {
    fn default() -> Self {
        Self {
            worktree_keep_when: WorktreeKeepWhen::UncommittedChanges,
            worktree_after_days: None,
            worktree_settled_after_days: None,
            worktree_on_merge: false,
            worktree_on_delete: false,
            worktree_unchanged: false,
            browser_artifacts_after_days: None,
            logs_after_days: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsFullWireProjectSettingsOverridesValue {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_cleanup: Option<Option<ServerSettingsFullWireWorktreeCleanup>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_runtime_mode: Option<RuntimeMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<ThreadEnvMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub new_worktrees_start_from_origin: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_worktree_submodules"
    )]
    pub worktree_submodules: Option<WorktreeSubmodules>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_auto_pull: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_project_scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_browser_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_device_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_generation_model_selection: Option<ModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub thread_title_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writer_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_guide_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub review_guide_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writing_style: Option<SourceControlWritingStyleSettings>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub remove_agent_credits_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_naming_mode: Option<BranchNamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_prefix: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pull_request_merge_method: Option<Option<PullRequestMergeMethod>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_f64",
        serialize_with = "json::numbers"
    )]
    pub sidebar_auto_settle_after_days: Option<Option<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_keep_pull_requests: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub continue_threads_after_server_update: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub response_streaming_mode: Option<ResponseStreamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_instances: Option<IndexMap<ProviderInstanceId, ProjectProviderInstanceOverride>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_index_map_string_mcp_server_proje"
    )]
    pub mcp_servers: Option<IndexMap<String, McpServerProjectOverride>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_index_map_string_bool"
    )]
    pub disabled_skills: Option<IndexMap<String, bool>>,
    /// Keys this build does not know, kept so a whole-entry write does not drop them.
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceControlWritingStyleSettings {
    #[serde(
        default = "default_source_control_writing_style_settings_mode",
        deserialize_with = "de_null_default_source_control_writing_style_mode"
    )]
    pub mode: SourceControlWritingStyleMode,
    #[serde(default, deserialize_with = "de_string")]
    pub custom_instructions: String,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub follow_change_request_templates: bool,
}
impl Default for SourceControlWritingStyleSettings {
    fn default() -> Self {
        Self {
            mode: SourceControlWritingStyleMode::RepoConventions,
            custom_instructions: String::new(),
            follow_change_request_templates: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectProviderInstanceOverride {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServerSettingsFullWireCompactIdleThreads {
    Flag(bool),
    IdleCompactionMode(IdleCompactionMode),
}

tagged_union! {
pub enum SnoozePresetSetting: "kind" {
After(SnoozePresetSettingAfter) = Some("after"),
At(SnoozePresetSettingAt) = Some("at"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnoozePresetSettingAfter {
    pub kind: lit::After,
    #[serde(deserialize_with = "de_u64_2")]
    pub minutes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnoozePresetSettingAt {
    pub kind: lit::At,
    pub day: SnoozePresetDay,
    #[serde(deserialize_with = "de_string_5")]
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundActivitySettings {
    #[serde(
        default = "default_background_activity_settings_schema_version",
        deserialize_with = "de_null_default_n1"
    )]
    pub schema_version: lit::N1,
    #[serde(
        default = "default_background_activity_settings_profile",
        deserialize_with = "de_null_default_background_activity_profile_selection"
    )]
    pub profile: BackgroundActivityProfileSelection,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub base_profile: Option<BackgroundActivityProfile>,
    #[serde(
        default = "default_background_activity_settings_overrides",
        deserialize_with = "de_null_default_background_activity_overrides"
    )]
    pub overrides: BackgroundActivityOverrides,
}
impl Default for BackgroundActivitySettings {
    fn default() -> Self {
        Self {
            schema_version: lit::N1,
            profile: BackgroundActivityProfileSelection::Balanced,
            base_profile: None,
            overrides: BackgroundActivityOverrides {
                automatic_git_fetch_interval: None,
                provider_health_refresh_interval: None,
                host_power_monitor_active_interval: None,
                host_power_monitor_idle_interval: None,
                pause_when_host_locked: None,
                pause_when_host_low_power: None,
                pause_when_client_low_power: None,
                pause_when_on_battery: None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundActivityOverrides {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub automatic_git_fetch_interval: Option<DurationMillis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_health_refresh_interval: Option<DurationMillis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub host_power_monitor_active_interval: Option<DurationMillis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub host_power_monitor_idle_interval: Option<DurationMillis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pause_when_host_locked: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pause_when_host_low_power: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pause_when_client_low_power: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pause_when_on_battery: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservabilitySettings {
    #[serde(default, deserialize_with = "de_string")]
    pub otlp_traces_url: String,
    #[serde(default, deserialize_with = "de_string")]
    pub otlp_metrics_url: String,
    #[serde(default, deserialize_with = "de_string")]
    pub otlp_logs_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimitSourceConfig {
    pub kind: lit::Http,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub label: Option<String>,
    #[serde(deserialize_with = "de_string_4_2")]
    pub url: String,
    #[serde(
        default = "default_usage_limit_source_config_management_key",
        deserialize_with = "de_null_default_settings_secret_value"
    )]
    pub management_key: SettingsSecretValue,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextGeneratorConfig {
    pub kind: TextGeneratorKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub label: Option<String>,
    #[serde(deserialize_with = "de_string_6")]
    pub base_url: String,
    #[serde(
        default = "default_usage_limit_source_config_management_key",
        deserialize_with = "de_null_default_settings_secret_value"
    )]
    pub api_key: SettingsSecretValue,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretProviderConfig {
    pub kind: SecretProviderKind,
    #[serde(deserialize_with = "de_string_4_2")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub config: Option<Value>,
}

text_newtype!(
    SecretProviderKind,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Max(64),
        Rule::Pattern("^[a-zA-Z0-9][a-zA-Z0-9_-]*$")
    ]
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServerSettingsFullWireUsageHistoryRetentionDays {
    #[serde(deserialize_with = "de_u64_3")]
    Number(u64),
    Member1(lit::Unlimited),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageModelPriceOverride {
    #[serde(deserialize_with = "de_f64", serialize_with = "json::numbers")]
    pub input_cost_per_million_tokens: f64,
    #[serde(deserialize_with = "de_f64", serialize_with = "json::numbers")]
    pub output_cost_per_million_tokens: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_f64_2",
        serialize_with = "json::numbers"
    )]
    pub cache_read_cost_per_million_tokens: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_f64_2",
        serialize_with = "json::numbers"
    )]
    pub cache_write_cost_per_million_tokens: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexMcpToolApproval {
    pub project_id: ProjectId,
    pub instance_id: ProviderInstanceId,
    pub server: CodexMcpToolApprovalServer,
    #[serde(deserialize_with = "de_string_4_2")]
    pub tool: String,
}

string_enum! {
pub enum CodexMcpToolApprovalServer {
T3Code = "t3-code",
T3CodeDirect = "t3-code-direct",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsWirePatch {
    pub set: IndexMap<String, Value>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub reset: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntigravitySettings {
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub enabled: bool,
    #[serde(
        default = "default_antigravity_settings_auth_method",
        deserialize_with = "de_null_default_antigravity_auth_method"
    )]
    pub auth_method: AntigravityAuthMethod,
    #[serde(
        default = "default_usage_limit_source_config_management_key",
        deserialize_with = "de_null_default_settings_secret_value"
    )]
    pub api_key: SettingsSecretValue,
    #[serde(default, deserialize_with = "de_string")]
    pub gcp_project: String,
    #[serde(default, deserialize_with = "de_string")]
    pub gcp_location: String,
    #[serde(default, deserialize_with = "de_string")]
    pub binary_path: String,
    #[serde(default, deserialize_with = "de_null_default_vec_custom_model_setting")]
    pub custom_models: Vec<CustomModelSetting>,
}
impl Default for AntigravitySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            auth_method: AntigravityAuthMethod::OauthPersonal,
            api_key: SettingsSecretValue::Text(String::new()),
            gcp_project: String::new(),
            gcp_location: String::new(),
            binary_path: String::new(),
            custom_models: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeSettings {
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enabled: bool,
    #[serde(
        default = "default_claude_settings_binary_path",
        deserialize_with = "de_string_7"
    )]
    pub binary_path: String,
    #[serde(default, deserialize_with = "de_string")]
    pub home_path: String,
    #[serde(default, deserialize_with = "de_null_default_vec_custom_model_setting")]
    pub custom_models: Vec<CustomModelSetting>,
    #[serde(default, deserialize_with = "de_null_default_string")]
    pub launch_args: String,
    #[serde(default, deserialize_with = "de_string_8")]
    pub auto_compact_window: String,
    #[serde(
        default = "default_claude_settings_idle_compaction",
        deserialize_with = "de_null_default_claude_settings_idle_compaction"
    )]
    pub idle_compaction: ClaudeSettingsIdleCompaction,
}
impl Default for ClaudeSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            binary_path: "claude".to_owned(),
            home_path: String::new(),
            custom_models: Vec::new(),
            launch_args: String::new(),
            auto_compact_window: String::new(),
            idle_compaction: ClaudeSettingsIdleCompaction::Default,
        }
    }
}

string_enum! {
pub enum ClaudeSettingsIdleCompaction {
Default = "default",
OnReturn = "onReturn",
BeforeCacheExpires = "beforeCacheExpires",
Off = "off",
}
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatch {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub revoke_codex_mcp_tool_approvals: Option<Vec<CodexMcpToolApproval>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_model_favorites: Option<Vec<ClientServerSettingsPatchSetModelFavoritesItem>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_models_hidden: Option<Vec<ClientServerSettingsPatchSetModelsHiddenItem>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_provider_model_order: Option<ClientServerSettingsPatchSetProviderModelOrder>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub favorites: Option<Vec<ModelFavorite>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_model_preferences:
        Option<IndexMap<ProviderInstanceId, ServerSettingsFullWireProviderModelPreferencesValue>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub migrate_model_preferences: Option<ClientServerSettingsPatchMigrateModelPreferences>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_cleanup: Option<Option<ClientServerSettingsPatchWorktreeCleanup>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub storage_cleanup: Option<ClientServerSettingsPatchStorageCleanup>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub worktrees_directory: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub fast_worktree_checkout: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub delete_old_tool_calls: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub response_streaming_mode: Option<ResponseStreamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_provider_update_checks: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub auto_update_providers: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub continue_threads_after_server_update: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub keep_awake_while_agents_work: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_browser_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_preview_tunnel: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_agent_browser_access_overrides: Option<IndexMap<ProjectId, Option<bool>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_auto_pull: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_project_scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_script_overrides: Option<IndexMap<ProjectId, Option<Vec<ProjectScript>>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_auto_pull_overrides: Option<IndexMap<ProjectId, Option<bool>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_runtime_mode: Option<RuntimeMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub fallback_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_settings_overrides:
        Option<IndexMap<ProjectId, Option<ClientServerSettingsPatchProjectSettingsOverridesValue>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_device_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_device_support: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub device_onboarding_completed: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub github_star_prompt_dismissed: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_ssh_device_host_config"
    )]
    pub device_hosts: Option<Vec<SshDeviceHostConfig>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_eas_device_host_config"
    )]
    pub eas_device_hosts: Option<Vec<EasDeviceHostConfig>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_simlock_device_host_config"
    )]
    pub simlock_device_hosts: Option<Vec<SimlockDeviceHostConfig>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub simlock_device_hosts_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_f64",
        serialize_with = "json::numbers"
    )]
    pub sidebar_auto_settle_after_days: Option<Option<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_idle_threads: Option<ServerSettingsFullWireCompactIdleThreads>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub idle_compaction: Option<IdleCompactionMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_keep_pull_requests: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub auto_resume_limited_threads: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snooze_limited_threads: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_snooze_preset_setting"
    )]
    pub snooze_presets: Option<Vec<SnoozePresetSetting>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub hidden_thread_tags: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub hide_tagged_threads: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_groups_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub workflows_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3_2"
    )]
    pub workflow_skipped_runs_kept: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub prompt_suggestions_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub background_compaction_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mcp_gateway_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub eager_mcp_servers: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_mcp_server_eager: Option<ClientServerSettingsPatchSetMcpServerEager>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub dismissed_mcp_sign_ins: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub disabled_agent_mcp_servers: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_agent_mcp_server_off: Option<ClientServerSettingsPatchSetAgentMcpServerOff>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub background_activity: Option<ClientServerSettingsPatchBackgroundActivity>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub automatic_git_fetch_interval: Option<DurationMillis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_health_refresh_interval: Option<DurationMillis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub background_activity_profile: Option<BackgroundActivityProfile>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub environment_icon: Option<Option<EnvironmentMachineKind>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub environment_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<Option<ThreadEnvMode>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub new_worktrees_start_from_origin: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_submodules: Option<Option<WorktreeSubmodules>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub add_project_base_directory: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub ghq_clone_layout: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_generation_model_selection:
        Option<ClientServerSettingsPatchTextGenerationModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub thread_title_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_naming_mode: Option<BranchNamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_prefix: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub remove_agent_credits_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writing_style: Option<ClientServerSettingsPatchSourceControlWritingStyle>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writer_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_guides_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_guide_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub review_guide_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pull_request_merge_method: Option<Option<PullRequestMergeMethod>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub observability: Option<ClientServerSettingsPatchObservability>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_hosts: Option<IndexMap<String, IndexMap<String, Value>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub offered_source_control_providers: Option<IndexMap<String, bool>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_instances: Option<IndexMap<ProviderInstanceId, ProviderInstanceConfig>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub usage_limit_sources: Option<IndexMap<UsageLimitSourceId, Option<UsageLimitSourceConfig>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_generators:
        Option<IndexMap<ProviderInstanceId, Option<ClientServerSettingsPatchTextGeneratorsValue>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub secret_providers:
        Option<IndexMap<SecretProviderId, Option<ClientServerSettingsPatchSecretProvidersValue>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub usage_history_retention_days: Option<ServerSettingsFullWireUsageHistoryRetentionDays>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_option_usage_mod"
    )]
    pub usage_price_overrides: Option<IndexMap<String, Option<UsageModelPriceOverride>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_option_string"
    )]
    pub usage_model_aliases: Option<IndexMap<String, Option<String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_option_mcp_serve"
    )]
    pub mcp_servers: Option<IndexMap<String, Option<McpServerConfig>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub remove_project_mcp_server: Option<ClientServerSettingsPatchRemoveProjectMcpServer>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string_2"
    )]
    pub disabled_skills: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchSetModelFavoritesItem {
    pub provider: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_4_2")]
    pub model: String,
    pub favorite: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchSetModelsHiddenItem {
    pub provider: ProviderInstanceId,
    #[serde(deserialize_with = "de_string_4_2")]
    pub model: String,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchSetProviderModelOrder {
    pub provider: ProviderInstanceId,
    #[serde(deserialize_with = "de_vec_string_3")]
    pub model_order: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchMigrateModelPreferences {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub favorites: Option<Vec<ModelFavorite>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_model_preferences:
        Option<IndexMap<ProviderInstanceId, ServerSettingsFullWireProviderModelPreferencesValue>>,
}

tagged_union! {
pub enum ClientServerSettingsPatchWorktreeCleanup: "mode" {
Off(ClientServerSettingsPatchWorktreeCleanupOff) = Some("off"),
Custom(ClientServerSettingsPatchWorktreeCleanupCustom) = Some("custom"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchWorktreeCleanupOff {
    pub mode: lit::Off,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchWorktreeCleanupCustom {
    pub mode: lit::Custom,
    pub rules: ClientServerSettingsPatchWorktreeCleanupCustomRules,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchWorktreeCleanupCustomRules {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_keep_when: Option<WorktreeKeepWhen>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub worktree_after_days: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64_2"
    )]
    pub worktree_settled_after_days: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_on_delete: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_unchanged: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchStorageCleanup {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_keep_when: Option<WorktreeKeepWhen>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub worktree_after_days: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64_2"
    )]
    pub worktree_settled_after_days: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_on_delete: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_unchanged: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub browser_artifacts_after_days: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub logs_after_days: Option<Option<u64>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchProjectSettingsOverridesValue {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_cleanup: Option<Option<ServerSettingsFullWireWorktreeCleanup>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_runtime_mode: Option<RuntimeMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<ThreadEnvMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub new_worktrees_start_from_origin: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_worktree_submodules"
    )]
    pub worktree_submodules: Option<WorktreeSubmodules>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_auto_pull: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_project_scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_browser_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_device_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_generation_model_selection: Option<ModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub thread_title_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writer_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_guide_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub review_guide_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writing_style: Option<SourceControlWritingStyleSettings>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub remove_agent_credits_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_naming_mode: Option<BranchNamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_prefix: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pull_request_merge_method: Option<Option<PullRequestMergeMethod>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_f64",
        serialize_with = "json::numbers"
    )]
    pub sidebar_auto_settle_after_days: Option<Option<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_keep_pull_requests: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub continue_threads_after_server_update: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub response_streaming_mode: Option<ResponseStreamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_instances: Option<IndexMap<ProviderInstanceId, ProjectProviderInstanceOverride>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_index_map_string_mcp_server_proje"
    )]
    pub mcp_servers: Option<IndexMap<String, McpServerProjectOverride>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_index_map_string_bool"
    )]
    pub disabled_skills: Option<IndexMap<String, bool>>,
    /// Keys this build does not know, kept so a whole-entry write does not drop them.
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchSetMcpServerEager {
    pub name: String,
    pub eager: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchSetAgentMcpServerOff {
    pub name: String,
    pub off: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchBackgroundActivity {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub schema_version: Option<lit::N1>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub profile: Option<BackgroundActivityProfileSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub base_profile: Option<BackgroundActivityProfile>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub overrides: Option<BackgroundActivityOverrides>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchTextGenerationModelSelection {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub instance_id: Option<ProviderInstanceId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2_2"
    )]
    pub model: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub options: Option<ProviderOptionSelections>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchSourceControlWritingStyle {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mode: Option<SourceControlWritingStyleMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub custom_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub follow_change_request_templates: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchObservability {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub otlp_traces_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub otlp_metrics_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub otlp_logs_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClientServerSettingsPatchTextGeneratorsValue {
    TextGeneratorConfig(TextGeneratorConfig),
    TextGeneratorUpdate(TextGeneratorUpdate),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextGeneratorUpdate {
    pub update: TextGeneratorConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchSecretProvidersValue {
    pub kind: SecretProviderKind,
    #[serde(deserialize_with = "de_string_9")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub config: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientServerSettingsPatchRemoveProjectMcpServer {
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string_10")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientSettingsSchema {
    #[serde(
        default = "default_client_settings_schema_notification_mode",
        deserialize_with = "de_null_default_notification_mode"
    )]
    pub notification_mode: NotificationMode,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub host_request_notifications_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub in_app_notifications_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub notifications_only_when_needed: bool,
    #[serde(
        default = "default_client_settings_schema_diff_color_scheme",
        deserialize_with = "de_null_default_diff_color_scheme"
    )]
    pub diff_color_scheme: DiffColorScheme,
    #[serde(
        default = "default_client_settings_schema_chat_width",
        deserialize_with = "de_null_default_chat_width"
    )]
    pub chat_width: ChatWidth,
    #[serde(
        default = "default_client_settings_schema_html_preview_width",
        deserialize_with = "de_null_default_html_preview_width"
    )]
    pub html_preview_width: HtmlPreviewWidth,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub usage_limits_show_used: bool,
    #[serde(
        default = "default_client_settings_schema_effort_display",
        deserialize_with = "de_null_default_effort_display"
    )]
    pub effort_display: EffortDisplay,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub load_balancing_enabled: bool,
    #[serde(default, deserialize_with = "de_index_map_string_u64")]
    pub load_balancing_weights: IndexMap<String, u64>,
    #[serde(
        default = "default_client_settings_schema_appearance_contrast",
        deserialize_with = "de_u64_4"
    )]
    pub appearance_contrast: u64,
    #[serde(default, deserialize_with = "de_u64_5")]
    pub panel_animation_duration_ms: u64,
    #[serde(
        default = "default_client_settings_schema_browser_default_viewport",
        deserialize_with = "de_null_default_preview_viewport_setting"
    )]
    pub browser_default_viewport: PreviewViewportSetting,
    #[serde(
        default = "default_client_settings_schema_browser_default_zoom_factor",
        deserialize_with = "de_f64_2",
        serialize_with = "json::numbers"
    )]
    pub browser_default_zoom_factor: f64,
    #[serde(
        default = "default_client_settings_schema_browser_default_appearance",
        deserialize_with = "de_null_default_preview_appearance_preference"
    )]
    pub browser_default_appearance: PreviewAppearancePreference,
    #[serde(
        default = "default_client_settings_schema_browser_recording_frame_rate",
        deserialize_with = "de_u64_6"
    )]
    pub browser_recording_frame_rate: u64,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub browser_recording_show_key_presses: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub browser_recording_show_mouse_presses: bool,
    #[serde(
        default = "default_client_settings_schema_browser_link_target",
        deserialize_with = "de_null_default_browser_link_target"
    )]
    pub browser_link_target: BrowserLinkTarget,
    #[serde(
        default = "default_client_settings_schema_browser_search_engine",
        deserialize_with = "de_null_default_browser_search_engine"
    )]
    pub browser_search_engine: BrowserSearchEngine,
    #[serde(default, deserialize_with = "de_string_11")]
    pub browser_custom_search_url: String,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub browser_auto_show_floating_preview: bool,
    #[serde(default, deserialize_with = "de_null_default_vec_browser_profile")]
    pub browser_profiles: Vec<BrowserProfile>,
    #[serde(
        default = "default_client_settings_schema_browser_default_profile_id",
        deserialize_with = "de_string_12"
    )]
    pub browser_default_profile_id: String,
    #[serde(
        default = "default_client_settings_schema_confirm_quit",
        deserialize_with = "de_null_default_quit_confirmation_mode"
    )]
    pub confirm_quit: QuitConfirmationMode,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub confirm_thread_archive: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub confirm_terminal_close: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub confirm_thread_delete: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub confirm_thread_unpin: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub diff_files_collapsed: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub diff_ignore_whitespace: bool,
    #[serde(
        default = "default_client_settings_schema_diff_layout",
        deserialize_with = "de_null_default_diff_layout"
    )]
    pub diff_layout: DiffLayout,
    #[serde(
        default = "default_client_settings_schema_environment_identification_mode",
        deserialize_with = "de_null_default_environment_identification_mode"
    )]
    pub environment_identification_mode: EnvironmentIdentificationMode,
    #[serde(
        default = "default_client_settings_schema_glass_opacity",
        deserialize_with = "de_u64_7"
    )]
    pub glass_opacity: u64,
    #[serde(
        default = "default_client_settings_schema_font_size_interface",
        deserialize_with = "de_u64_8"
    )]
    pub font_size_interface: u64,
    #[serde(
        default = "default_client_settings_schema_font_size_prompt",
        deserialize_with = "de_u64_8_2"
    )]
    pub font_size_prompt: u64,
    #[serde(
        default = "default_client_settings_schema_font_size_code",
        deserialize_with = "de_u64_9"
    )]
    pub font_size_code: u64,
    #[serde(
        default = "default_client_settings_schema_font_size_terminal",
        deserialize_with = "de_u64_10"
    )]
    pub font_size_terminal: u64,
    #[serde(default, deserialize_with = "de_string_13")]
    pub font_family_code: String,
    #[serde(default, deserialize_with = "de_string_13")]
    pub font_family_composer: String,
    #[serde(default, deserialize_with = "de_string_13")]
    pub font_family_sans: String,
    #[serde(default, deserialize_with = "de_string_13")]
    pub font_family_terminal: String,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub font_smoothing: bool,
    #[serde(default)]
    pub onboarding_completed_at: Option<String>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub github_star_prompt_dismissed: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub labs_warning_accepted: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub persist_composer_context_strip: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub shared_panel_width: bool,
    #[serde(default, deserialize_with = "de_null_default_vec_model_favorite")]
    pub favorites: Vec<ModelFavorite>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_provider_instance_id_server_se"
    )]
    pub provider_model_preferences:
        IndexMap<ProviderInstanceId, ServerSettingsFullWireProviderModelPreferencesValue>,
    #[serde(
        default,
        deserialize_with = "de_index_map_string_pull_request_merge_meth"
    )]
    pub pull_request_merge_method_overrides: IndexMap<String, PullRequestMergeMethod>,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub pull_request_links_open_in_app: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub composer_rich_text_enabled: bool,
    #[serde(
        default = "default_client_settings_schema_send_shortcut",
        deserialize_with = "de_null_default_client_settings_schema_send_shortcut"
    )]
    pub send_shortcut: ClientSettingsSchemaSendShortcut,
    #[serde(
        default = "default_client_settings_schema_follow_up_behavior",
        deserialize_with = "de_null_default_client_settings_schema_follow_up_behavio"
    )]
    pub follow_up_behavior: ClientSettingsSchemaFollowUpBehavior,
    #[serde(
        default = "default_client_settings_schema_side_thread_open_target",
        deserialize_with = "de_null_default_side_thread_open_target"
    )]
    pub side_thread_open_target: SideThreadOpenTarget,
    #[serde(
        default = "default_client_settings_schema_file_link_open_target",
        deserialize_with = "de_null_default_client_settings_schema_file_link_open_ta"
    )]
    pub file_link_open_target: ClientSettingsSchemaFileLinkOpenTarget,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub proactive_panels_enabled: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub show_skills_in_slash_menu: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub boring_sidebar_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub boring_sidebar_multiline_rows: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub thread_popout_windows_enabled: bool,
    #[serde(
        default = "default_client_settings_schema_tool_call_visibility",
        deserialize_with = "de_null_default_tool_call_visibility"
    )]
    pub tool_call_visibility: ToolCallVisibility,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub open_threads_at_last_user_message: bool,
    #[serde(
        default = "default_client_settings_schema_screen_reader_announcements",
        deserialize_with = "de_null_default_screen_reader_announcements"
    )]
    pub screen_reader_announcements: ScreenReaderAnnouncements,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub screen_reader_window_title: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub thread_details_usage_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_index_map_string_bool")]
    pub thread_details_items: IndexMap<String, bool>,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub thread_details_order: Vec<String>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_string_vec_string"
    )]
    pub sidebar_row_layout: IndexMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "de_null_default_string")]
    pub sidebar_row_layout_set_at: String,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub sidebar_working_shelf_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub sidebar_thread_group_tint: bool,
    #[serde(
        default = "default_client_settings_schema_sidebar_project_grouping_mode",
        deserialize_with = "de_null_default_sidebar_project_grouping_mode"
    )]
    pub sidebar_project_grouping_mode: SidebarProjectGroupingMode,
    #[serde(
        default,
        deserialize_with = "de_index_map_string_sidebar_project_groupin"
    )]
    pub sidebar_project_grouping_overrides: IndexMap<String, SidebarProjectGroupingMode>,
    #[serde(
        default = "default_client_settings_schema_sidebar_project_sort_order",
        deserialize_with = "de_null_default_sidebar_project_sort_order"
    )]
    pub sidebar_project_sort_order: SidebarProjectSortOrder,
    #[serde(
        default = "default_client_settings_schema_sidebar_thread_sort_order",
        deserialize_with = "de_null_default_sidebar_thread_sort_order"
    )]
    pub sidebar_thread_sort_order: SidebarThreadSortOrder,
    #[serde(
        default = "default_client_settings_schema_timestamp_format",
        deserialize_with = "de_null_default_timestamp_format"
    )]
    pub timestamp_format: TimestampFormat,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub snap_shot_enabled: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub snap_shot_include_accessibility: bool,
    #[serde(
        default = "default_client_settings_schema_snap_shot_shortcut",
        deserialize_with = "de_null_default_snap_shot_shortcut"
    )]
    pub snap_shot_shortcut: SnapShotShortcut,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub snap_shot_play_sound: bool,
    #[serde(
        default = "default_client_settings_schema_snap_shot_sound",
        deserialize_with = "de_null_default_snap_shot_sound"
    )]
    pub snap_shot_sound: SnapShotSound,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub snap_shot_flash: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub snap_shot_animations: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub word_wrap: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub math_rendering_enabled: bool,
}
impl Default for ClientSettingsSchema {
    fn default() -> Self {
        Self {
            notification_mode: NotificationMode::Off,
            host_request_notifications_enabled: true,
            in_app_notifications_enabled: false,
            notifications_only_when_needed: false,
            diff_color_scheme: DiffColorScheme::RedGreen,
            chat_width: ChatWidth::Comfortable,
            html_preview_width: HtmlPreviewWidth::Chat,
            usage_limits_show_used: false,
            effort_display: EffortDisplay::Label,
            load_balancing_enabled: false,
            load_balancing_weights: IndexMap::new(),
            appearance_contrast: 100,
            panel_animation_duration_ms: 0,
            browser_default_viewport: PreviewViewportSetting::Fill(PreviewViewportSettingFill {
                tag: lit::Fill,
            }),
            browser_default_zoom_factor: 1.0,
            browser_default_appearance: PreviewAppearancePreference::System,
            browser_recording_frame_rate: 30,
            browser_recording_show_key_presses: false,
            browser_recording_show_mouse_presses: false,
            browser_link_target: BrowserLinkTarget::System,
            browser_search_engine: BrowserSearchEngine::Duckduckgo,
            browser_custom_search_url: String::new(),
            browser_auto_show_floating_preview: true,
            browser_profiles: Vec::new(),
            browser_default_profile_id: "default".to_owned(),
            confirm_quit: QuitConfirmationMode::Hold,
            confirm_thread_archive: false,
            confirm_terminal_close: true,
            confirm_thread_delete: true,
            confirm_thread_unpin: false,
            diff_files_collapsed: true,
            diff_ignore_whitespace: true,
            diff_layout: DiffLayout::Stacked,
            environment_identification_mode: EnvironmentIdentificationMode::Artwork,
            glass_opacity: 80,
            font_size_interface: 16,
            font_size_prompt: 14,
            font_size_code: 13,
            font_size_terminal: 12,
            font_family_code: String::new(),
            font_family_composer: String::new(),
            font_family_sans: String::new(),
            font_family_terminal: String::new(),
            font_smoothing: true,
            onboarding_completed_at: None,
            github_star_prompt_dismissed: false,
            labs_warning_accepted: false,
            persist_composer_context_strip: false,
            shared_panel_width: false,
            favorites: Vec::new(),
            provider_model_preferences: IndexMap::new(),
            pull_request_merge_method_overrides: IndexMap::new(),
            pull_request_links_open_in_app: true,
            composer_rich_text_enabled: true,
            send_shortcut: ClientSettingsSchemaSendShortcut::Enter,
            follow_up_behavior: ClientSettingsSchemaFollowUpBehavior::Steer,
            side_thread_open_target: SideThreadOpenTarget::Panel,
            file_link_open_target: ClientSettingsSchemaFileLinkOpenTarget::Dialog,
            proactive_panels_enabled: false,
            show_skills_in_slash_menu: true,
            boring_sidebar_enabled: false,
            boring_sidebar_multiline_rows: false,
            thread_popout_windows_enabled: false,
            tool_call_visibility: ToolCallVisibility::ShowAll,
            open_threads_at_last_user_message: false,
            screen_reader_announcements: ScreenReaderAnnouncements::Status,
            screen_reader_window_title: false,
            thread_details_usage_enabled: false,
            thread_details_items: IndexMap::new(),
            thread_details_order: Vec::new(),
            sidebar_row_layout: IndexMap::new(),
            sidebar_row_layout_set_at: String::new(),
            sidebar_working_shelf_enabled: true,
            sidebar_thread_group_tint: false,
            sidebar_project_grouping_mode: SidebarProjectGroupingMode::Repository,
            sidebar_project_grouping_overrides: IndexMap::new(),
            sidebar_project_sort_order: SidebarProjectSortOrder::UpdatedAt,
            sidebar_thread_sort_order: SidebarThreadSortOrder::UpdatedAt,
            timestamp_format: TimestampFormat::Locale,
            snap_shot_enabled: false,
            snap_shot_include_accessibility: true,
            snap_shot_shortcut: SnapShotShortcut::Member0(SnapShotShortcutMember0 {
                kind: lit::BothShiftKeys,
            }),
            snap_shot_play_sound: true,
            snap_shot_sound: SnapShotSound::SoftPop,
            snap_shot_flash: true,
            snap_shot_animations: true,
            word_wrap: true,
            math_rendering_enabled: false,
        }
    }
}

string_enum! {
pub enum ClientSettingsSchemaSendShortcut {
Enter = "enter",
ModEnterMultiline = "mod-enter-multiline",
ModEnter = "mod-enter",
}
}

string_enum! {
pub enum ClientSettingsSchemaFollowUpBehavior {
Queue = "queue",
Steer = "steer",
}
}

string_enum! {
pub enum ClientSettingsSchemaFileLinkOpenTarget {
Dialog = "dialog",
Panel = "panel",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SnapShotShortcut {
    Member0(SnapShotShortcutMember0),
    Modifier(SnapShotShortcutModifier),
    SnapShotKeyChord(SnapShotKeyChord),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapShotShortcutMember0 {
    pub kind: lit::BothShiftKeys,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapShotShortcutModifier {
    pub kind: lit::ModifierPair,
    pub modifier: SnapShotModifier,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct SnapShotKeyChord {
    #[serde(deserialize_with = "de_string_14")]
    pub key: String,
    pub meta_key: bool,
    pub ctrl_key: bool,
    pub shift_key: bool,
    pub alt_key: bool,
    pub mod_key: bool,
}
checked!(SnapShotKeyChord, check_snap_shot_key_chord);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexSettings {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub setup_mode: Option<CodexSettingsSetupMode>,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enabled: bool,
    #[serde(
        default = "default_codex_settings_binary_path",
        deserialize_with = "de_string_15"
    )]
    pub binary_path: String,
    #[serde(default, deserialize_with = "de_string")]
    pub home_path: String,
    #[serde(default, deserialize_with = "de_string")]
    pub shadow_home_path: String,
    #[serde(default, deserialize_with = "de_string_16")]
    pub launch_args: String,
    #[serde(default, deserialize_with = "de_null_default_vec_custom_model_setting")]
    pub custom_models: Vec<CustomModelSetting>,
}
impl Default for CodexSettings {
    fn default() -> Self {
        Self {
            setup_mode: None,
            enabled: true,
            binary_path: "codex".to_owned(),
            home_path: String::new(),
            shadow_home_path: String::new(),
            launch_args: String::new(),
            custom_models: Vec::new(),
        }
    }
}

string_enum! {
pub enum CodexSettingsSetupMode {
Managed = "managed",
Existing = "existing",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseReclaimError {
    #[serde(rename = "_tag")]
    pub tag: lit::DatabaseReclaimError,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseStorageStatus {
    #[serde(serialize_with = "json::numbers")]
    pub database_bytes: f64,
    #[serde(serialize_with = "json::numbers")]
    pub reclaimable_bytes: f64,
    pub incremental_vacuum_enabled: bool,
    pub compact_command: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub can_reclaim: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub reclaim_failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListTextGeneratorModelsInput {
    pub id: ProviderInstanceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<TextGeneratorConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListTextGeneratorModelsResult {
    pub models: Vec<TextGeneratorModel>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub tested_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextGeneratorModel {
    #[serde(deserialize_with = "de_string_4_2")]
    pub id: String,
    #[serde(deserialize_with = "de_string_4_2")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSettingsOverrides {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_cleanup: Option<Option<ServerSettingsFullWireWorktreeCleanup>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_runtime_mode: Option<RuntimeMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<ThreadEnvMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub new_worktrees_start_from_origin: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_worktree_submodules"
    )]
    pub worktree_submodules: Option<WorktreeSubmodules>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_auto_pull: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_project_scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_browser_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_device_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_generation_model_selection: Option<ModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub thread_title_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writer_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_guide_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub review_guide_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writing_style: Option<SourceControlWritingStyleSettings>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub remove_agent_credits_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_naming_mode: Option<BranchNamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_prefix: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pull_request_merge_method: Option<Option<PullRequestMergeMethod>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_f64",
        serialize_with = "json::numbers"
    )]
    pub sidebar_auto_settle_after_days: Option<Option<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_keep_pull_requests: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub continue_threads_after_server_update: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub response_streaming_mode: Option<ResponseStreamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_instances: Option<IndexMap<ProviderInstanceId, ProjectProviderInstanceOverride>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_index_map_string_mcp_server_proje"
    )]
    pub mcp_servers: Option<IndexMap<String, McpServerProjectOverride>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_index_map_string_bool"
    )]
    pub disabled_skills: Option<IndexMap<String, bool>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettings {
    #[serde(default)]
    pub favorites: Option<Vec<ModelFavorite>>,
    #[serde(default)]
    pub provider_model_preferences:
        Option<IndexMap<ProviderInstanceId, ServerSettingsFullWireProviderModelPreferencesValue>>,
    #[serde(default)]
    pub worktree_cleanup: Option<ServerSettingsFullWireWorktreeCleanup>,
    #[serde(
        default = "default_server_settings_full_wire_storage_cleanup",
        deserialize_with = "de_null_default_storage_cleanup_settings"
    )]
    pub storage_cleanup: StorageCleanupSettings,
    #[serde(default, deserialize_with = "de_string")]
    pub worktrees_directory: String,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub fast_worktree_checkout: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub delete_old_tool_calls: bool,
    #[serde(default, deserialize_with = "de_vec_string")]
    pub previous_worktrees_directories: Vec<String>,
    #[serde(
        default = "default_server_settings_full_wire_response_streaming_mode",
        deserialize_with = "de_null_default_response_streaming_mode"
    )]
    pub response_streaming_mode: ResponseStreamingMode,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enable_provider_update_checks: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub auto_update_providers: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub continue_threads_after_server_update: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub keep_awake_while_agents_work: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enable_agent_browser_access: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enable_preview_tunnel: bool,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_bool"
    )]
    pub project_agent_browser_access_overrides: IndexMap<ProjectId, bool>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub default_auto_pull: bool,
    #[serde(default, deserialize_with = "de_null_default_vec_project_script")]
    pub default_project_scripts: Vec<ProjectScript>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_option_vec_project_"
    )]
    pub project_script_overrides: IndexMap<ProjectId, Option<Vec<ProjectScript>>>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_bool"
    )]
    pub project_auto_pull_overrides: IndexMap<ProjectId, bool>,
    #[serde(default)]
    pub default_model_selection: Option<ModelSelection>,
    #[serde(default)]
    pub fallback_model_selection: Option<ModelSelection>,
    #[serde(
        default = "default_server_settings_full_wire_default_runtime_mode",
        deserialize_with = "de_null_default_runtime_mode"
    )]
    pub default_runtime_mode: RuntimeMode,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_server_settings_ful"
    )]
    pub project_settings_overrides:
        IndexMap<ProjectId, ServerSettingsFullWireProjectSettingsOverridesValue>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub project_settings_folded: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub enable_agent_device_access: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub enable_device_support: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub device_onboarding_completed: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub github_star_prompt_dismissed: bool,
    #[serde(default, deserialize_with = "de_vec_ssh_device_host_config")]
    pub device_hosts: Vec<SshDeviceHostConfig>,
    #[serde(default, deserialize_with = "de_vec_eas_device_host_config")]
    pub eas_device_hosts: Vec<EasDeviceHostConfig>,
    #[serde(default, deserialize_with = "de_vec_simlock_device_host_config")]
    pub simlock_device_hosts: Vec<SimlockDeviceHostConfig>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub simlock_device_hosts_enabled: bool,
    #[serde(
        default = "default_server_settings_full_wire_sidebar_auto_settle_after_days",
        deserialize_with = "de_option_f64",
        serialize_with = "json::numbers"
    )]
    pub sidebar_auto_settle_after_days: Option<f64>,
    #[serde(
        default = "default_server_settings_full_wire_compact_idle_threads",
        deserialize_with = "de_null_default_server_settings_full_wire_compact_idle_t"
    )]
    pub compact_idle_threads: ServerSettingsFullWireCompactIdleThreads,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub idle_compaction: Option<IdleCompactionMode>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub snooze_limited_threads: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub auto_resume_limited_threads: bool,
    #[serde(
        default = "default_server_settings_full_wire_snooze_presets",
        deserialize_with = "de_vec_snooze_preset_setting"
    )]
    pub snooze_presets: Vec<SnoozePresetSetting>,
    #[serde(default, deserialize_with = "de_null_default_vec_string")]
    pub hidden_thread_tags: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub hide_tagged_threads: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub thread_groups_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub workflows_enabled: bool,
    #[serde(
        default = "default_server_settings_full_wire_workflow_skipped_runs_kept",
        deserialize_with = "de_u64"
    )]
    pub workflow_skipped_runs_kept: u64,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub prompt_suggestions_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub background_compaction_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub mcp_gateway_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub eager_mcp_servers: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub dismissed_mcp_sign_ins: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub disabled_agent_mcp_servers: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub sidebar_auto_settle_keep_pull_requests: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub sidebar_auto_settle_on_merge: bool,
    #[serde(
        default = "default_server_settings_full_wire_background_activity",
        deserialize_with = "de_null_default_background_activity_settings"
    )]
    pub background_activity: BackgroundActivitySettings,
    #[serde(
        default = "default_server_settings_full_wire_automatic_git_fetch_interval",
        deserialize_with = "de_null_default_duration_millis"
    )]
    pub automatic_git_fetch_interval: DurationMillis,
    #[serde(
        default = "default_server_settings_full_wire_provider_health_refresh_interval",
        deserialize_with = "de_null_default_duration_millis_2"
    )]
    pub provider_health_refresh_interval: DurationMillis,
    #[serde(
        default = "default_server_settings_full_wire_background_activity_profile",
        deserialize_with = "de_null_default_background_activity_profile"
    )]
    pub background_activity_profile: BackgroundActivityProfile,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_theme: String,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_theme_set_at: String,
    #[serde(
        default = "default_server_settings_full_wire_default_appearance",
        deserialize_with = "de_null_default_default_appearance_preference"
    )]
    pub default_appearance: DefaultAppearancePreference,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_appearance_set_at: String,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_string_vec_string"
    )]
    pub default_sidebar_row_layout: IndexMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_sidebar_row_layout_set_at: String,
    #[serde(
        default,
        deserialize_with = "de_lenient_option_environment_machine_kind"
    )]
    pub environment_icon: Option<EnvironmentMachineKind>,
    #[serde(default, deserialize_with = "de_string_3")]
    pub environment_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_thread_env_mode"
    )]
    pub default_thread_env_mode: Option<ThreadEnvMode>,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub new_worktrees_start_from_origin: bool,
    #[serde(default, deserialize_with = "de_lenient_option_worktree_submodules")]
    pub worktree_submodules: Option<WorktreeSubmodules>,
    #[serde(default, deserialize_with = "de_string")]
    pub add_project_base_directory: String,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub ghq_clone_layout: bool,
    #[serde(
        default = "default_server_settings_full_wire_text_generation_model_selection",
        deserialize_with = "de_null_default_model_selection"
    )]
    pub text_generation_model_selection: ModelSelection,
    #[serde(default, deserialize_with = "de_string")]
    pub thread_title_instructions: String,
    #[serde(
        default = "default_server_settings_full_wire_branch_naming_mode",
        deserialize_with = "de_null_default_branch_naming_mode"
    )]
    pub branch_naming_mode: BranchNamingMode,
    #[serde(
        default = "default_server_settings_full_wire_branch_name_prefix",
        deserialize_with = "de_string_4"
    )]
    pub branch_name_prefix: String,
    #[serde(default, deserialize_with = "de_string")]
    pub branch_name_instructions: String,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub remove_agent_credits_on_merge: bool,
    #[serde(
        default = "default_server_settings_full_wire_source_control_writing_style",
        deserialize_with = "de_null_default_source_control_writing_style_settings"
    )]
    pub source_control_writing_style: SourceControlWritingStyleSettings,
    #[serde(default)]
    pub source_control_writer_model_selection: Option<ModelSelection>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub review_guides_enabled: bool,
    #[serde(default)]
    pub review_guide_model_selection: Option<ModelSelection>,
    #[serde(default, deserialize_with = "de_string")]
    pub review_guide_instructions: String,
    #[serde(default)]
    pub pull_request_merge_method: Option<PullRequestMergeMethod>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_provider_instance_id_provider_"
    )]
    pub provider_instances: IndexMap<ProviderInstanceId, ProviderInstanceConfig>,
    #[serde(
        default = "default_server_settings_full_wire_observability",
        deserialize_with = "de_null_default_observability_settings"
    )]
    pub observability: ObservabilitySettings,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_string_index_map_string_value"
    )]
    pub source_control_hosts: IndexMap<String, IndexMap<String, Value>>,
    #[serde(default, deserialize_with = "de_null_default_index_map_string_bool")]
    pub offered_source_control_providers: IndexMap<String, bool>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_usage_limit_source_id_usage_li"
    )]
    pub usage_limit_sources: IndexMap<UsageLimitSourceId, UsageLimitSourceConfig>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_provider_instance_id_text_gene"
    )]
    pub text_generators: IndexMap<ProviderInstanceId, TextGeneratorConfig>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_secret_provider_id_secret_prov"
    )]
    pub secret_providers: IndexMap<SecretProviderId, SecretProviderConfig>,
    #[serde(
        default = "default_server_settings_full_wire_usage_history_retention_days",
        deserialize_with = "de_null_default_server_settings_full_wire_usage_history_"
    )]
    pub usage_history_retention_days: ServerSettingsFullWireUsageHistoryRetentionDays,
    #[serde(
        default,
        deserialize_with = "de_index_map_string_usage_model_price_overr"
    )]
    pub usage_price_overrides: IndexMap<String, UsageModelPriceOverride>,
    #[serde(default, deserialize_with = "de_index_map_string_string")]
    pub usage_model_aliases: IndexMap<String, String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_usage_model_filter"
    )]
    pub usage_model_filter: Option<UsageModelFilter>,
    #[serde(default, deserialize_with = "de_index_map_string_mcp_server_config")]
    pub mcp_servers: IndexMap<String, McpServerConfig>,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_codex_mcp_tool_approval"
    )]
    pub codex_mcp_tool_approvals: Vec<CodexMcpToolApproval>,
    #[serde(default, deserialize_with = "de_vec_string_2")]
    pub disabled_skills: Vec<String>,
}
impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            favorites: None,
            provider_model_preferences: None,
            worktree_cleanup: None,
            storage_cleanup: StorageCleanupSettings {
                worktree_keep_when: WorktreeKeepWhen::UncommittedChanges,
                worktree_after_days: None,
                worktree_settled_after_days: None,
                worktree_on_merge: false,
                worktree_on_delete: false,
                worktree_unchanged: false,
                browser_artifacts_after_days: None,
                logs_after_days: None,
            },
            worktrees_directory: String::new(),
            fast_worktree_checkout: false,
            delete_old_tool_calls: false,
            previous_worktrees_directories: Vec::new(),
            response_streaming_mode: ResponseStreamingMode::Paragraph,
            enable_provider_update_checks: true,
            auto_update_providers: false,
            continue_threads_after_server_update: true,
            keep_awake_while_agents_work: true,
            enable_agent_browser_access: true,
            enable_preview_tunnel: true,
            project_agent_browser_access_overrides: IndexMap::new(),
            default_auto_pull: false,
            default_project_scripts: Vec::new(),
            project_script_overrides: IndexMap::new(),
            project_auto_pull_overrides: IndexMap::new(),
            default_model_selection: None,
            fallback_model_selection: None,
            default_runtime_mode: RuntimeMode::FullAccess,
            project_settings_overrides: IndexMap::new(),
            project_settings_folded: false,
            enable_agent_device_access: false,
            enable_device_support: false,
            device_onboarding_completed: false,
            github_star_prompt_dismissed: false,
            device_hosts: Vec::new(),
            eas_device_hosts: Vec::new(),
            simlock_device_hosts: Vec::new(),
            simlock_device_hosts_enabled: false,
            sidebar_auto_settle_after_days: Some(7.0),
            compact_idle_threads: ServerSettingsFullWireCompactIdleThreads::Flag(false),
            idle_compaction: None,
            snooze_limited_threads: false,
            auto_resume_limited_threads: false,
            snooze_presets: vec![
                SnoozePresetSetting::After(SnoozePresetSettingAfter {
                    kind: lit::After,
                    minutes: 60,
                }),
                SnoozePresetSetting::After(SnoozePresetSettingAfter {
                    kind: lit::After,
                    minutes: 180,
                }),
                SnoozePresetSetting::At(SnoozePresetSettingAt {
                    kind: lit::At,
                    day: SnoozePresetDay::Today,
                    time: "18:00".to_owned(),
                }),
                SnoozePresetSetting::At(SnoozePresetSettingAt {
                    kind: lit::At,
                    day: SnoozePresetDay::Tomorrow,
                    time: "09:00".to_owned(),
                }),
                SnoozePresetSetting::At(SnoozePresetSettingAt {
                    kind: lit::At,
                    day: SnoozePresetDay::Monday,
                    time: "09:00".to_owned(),
                }),
            ],
            hidden_thread_tags: Vec::new(),
            hide_tagged_threads: false,
            thread_groups_enabled: false,
            workflows_enabled: false,
            workflow_skipped_runs_kept: 500,
            prompt_suggestions_enabled: true,
            background_compaction_enabled: false,
            mcp_gateway_enabled: false,
            eager_mcp_servers: Vec::new(),
            dismissed_mcp_sign_ins: Vec::new(),
            disabled_agent_mcp_servers: Vec::new(),
            sidebar_auto_settle_keep_pull_requests: false,
            sidebar_auto_settle_on_merge: true,
            background_activity: BackgroundActivitySettings {
                schema_version: lit::N1,
                profile: BackgroundActivityProfileSelection::Balanced,
                base_profile: None,
                overrides: BackgroundActivityOverrides {
                    automatic_git_fetch_interval: None,
                    provider_health_refresh_interval: None,
                    host_power_monitor_active_interval: None,
                    host_power_monitor_idle_interval: None,
                    pause_when_host_locked: None,
                    pause_when_host_low_power: None,
                    pause_when_client_low_power: None,
                    pause_when_on_battery: None,
                },
            },
            automatic_git_fetch_interval: DurationMillis::from_millis(30000.0),
            provider_health_refresh_interval: DurationMillis::from_millis(300000.0),
            background_activity_profile: BackgroundActivityProfile::Balanced,
            default_theme: String::new(),
            default_theme_set_at: String::new(),
            default_appearance: DefaultAppearancePreference::Empty,
            default_appearance_set_at: String::new(),
            default_sidebar_row_layout: IndexMap::new(),
            default_sidebar_row_layout_set_at: String::new(),
            environment_icon: None,
            environment_name: String::new(),
            default_thread_env_mode: None,
            new_worktrees_start_from_origin: true,
            worktree_submodules: None,
            add_project_base_directory: String::new(),
            ghq_clone_layout: false,
            text_generation_model_selection: ModelSelection {
                instance_id: ProviderInstanceId::trusted("codex"),
                model: "gpt-6-luna".to_owned(),
                options: Some(ProviderOptionSelections(vec![ProviderOptionSelection {
                    id: "reasoningEffort".to_owned(),
                    value: ProviderOptionSelectionValue::Text("low".to_owned()),
                }])),
            },
            thread_title_instructions: String::new(),
            branch_naming_mode: BranchNamingMode::Static,
            branch_name_prefix: "t3".to_owned(),
            branch_name_instructions: String::new(),
            remove_agent_credits_on_merge: false,
            source_control_writing_style: SourceControlWritingStyleSettings {
                mode: SourceControlWritingStyleMode::RepoConventions,
                custom_instructions: String::new(),
                follow_change_request_templates: true,
            },
            source_control_writer_model_selection: None,
            review_guides_enabled: false,
            review_guide_model_selection: None,
            review_guide_instructions: String::new(),
            pull_request_merge_method: None,
            provider_instances: IndexMap::new(),
            observability: ObservabilitySettings {
                otlp_traces_url: String::new(),
                otlp_metrics_url: String::new(),
                otlp_logs_url: String::new(),
            },
            source_control_hosts: IndexMap::new(),
            offered_source_control_providers: IndexMap::new(),
            usage_limit_sources: IndexMap::new(),
            text_generators: IndexMap::new(),
            secret_providers: IndexMap::new(),
            usage_history_retention_days: ServerSettingsFullWireUsageHistoryRetentionDays::Number(
                92,
            ),
            usage_price_overrides: IndexMap::new(),
            usage_model_aliases: IndexMap::new(),
            usage_model_filter: None,
            mcp_servers: IndexMap::new(),
            codex_mcp_tool_approvals: Vec::new(),
            disabled_skills: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsError {
    #[serde(rename = "_tag")]
    pub tag: lit::ServerSettingsError,
    pub settings_path: String,
    pub operation: ServerSettingsOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_variable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_setting: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_label: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsPatch {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub remember_codex_mcp_tool_approval: Option<CodexMcpToolApproval>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub revoke_codex_mcp_tool_approvals: Option<Vec<CodexMcpToolApproval>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_model_favorites: Option<Vec<ClientServerSettingsPatchSetModelFavoritesItem>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_models_hidden: Option<Vec<ClientServerSettingsPatchSetModelsHiddenItem>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_provider_model_order: Option<ClientServerSettingsPatchSetProviderModelOrder>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub favorites: Option<Vec<ModelFavorite>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_model_preferences:
        Option<IndexMap<ProviderInstanceId, ServerSettingsFullWireProviderModelPreferencesValue>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub migrate_model_preferences: Option<ClientServerSettingsPatchMigrateModelPreferences>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_cleanup: Option<Option<ClientServerSettingsPatchWorktreeCleanup>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub storage_cleanup: Option<ClientServerSettingsPatchStorageCleanup>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub worktrees_directory: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub fast_worktree_checkout: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub delete_old_tool_calls: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub response_streaming_mode: Option<ResponseStreamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_provider_update_checks: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub auto_update_providers: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub continue_threads_after_server_update: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub keep_awake_while_agents_work: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_browser_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_preview_tunnel: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_agent_browser_access_overrides: Option<IndexMap<ProjectId, Option<bool>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_auto_pull: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_project_scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_script_overrides: Option<IndexMap<ProjectId, Option<Vec<ProjectScript>>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_auto_pull_overrides: Option<IndexMap<ProjectId, Option<bool>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_runtime_mode: Option<RuntimeMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub fallback_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_settings_overrides:
        Option<IndexMap<ProjectId, Option<ClientServerSettingsPatchProjectSettingsOverridesValue>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_agent_device_access: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enable_device_support: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub device_onboarding_completed: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub github_star_prompt_dismissed: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_ssh_device_host_config"
    )]
    pub device_hosts: Option<Vec<SshDeviceHostConfig>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_eas_device_host_config"
    )]
    pub eas_device_hosts: Option<Vec<EasDeviceHostConfig>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_simlock_device_host_config"
    )]
    pub simlock_device_hosts: Option<Vec<SimlockDeviceHostConfig>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub simlock_device_hosts_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_f64",
        serialize_with = "json::numbers"
    )]
    pub sidebar_auto_settle_after_days: Option<Option<f64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub compact_idle_threads: Option<ServerSettingsFullWireCompactIdleThreads>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub idle_compaction: Option<IdleCompactionMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_keep_pull_requests: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sidebar_auto_settle_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub auto_resume_limited_threads: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub snooze_limited_threads: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_snooze_preset_setting"
    )]
    pub snooze_presets: Option<Vec<SnoozePresetSetting>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub hidden_thread_tags: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub hide_tagged_threads: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub thread_groups_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub workflows_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3_2"
    )]
    pub workflow_skipped_runs_kept: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub prompt_suggestions_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub background_compaction_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mcp_gateway_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub eager_mcp_servers: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_mcp_server_eager: Option<ClientServerSettingsPatchSetMcpServerEager>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub dismissed_mcp_sign_ins: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub disabled_agent_mcp_servers: Option<Vec<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub set_agent_mcp_server_off: Option<ClientServerSettingsPatchSetAgentMcpServerOff>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub background_activity: Option<ClientServerSettingsPatchBackgroundActivity>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub automatic_git_fetch_interval: Option<DurationMillis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_health_refresh_interval: Option<DurationMillis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub background_activity_profile: Option<BackgroundActivityProfile>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub default_theme: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub default_theme_set_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_appearance: Option<DefaultAppearancePreference>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub default_appearance_set_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_sidebar_row_layout: Option<IndexMap<String, Vec<String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_4"
    )]
    pub default_sidebar_row_layout_set_at: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub environment_icon: Option<Option<EnvironmentMachineKind>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_3"
    )]
    pub environment_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<Option<ThreadEnvMode>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub new_worktrees_start_from_origin: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_submodules: Option<Option<WorktreeSubmodules>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub add_project_base_directory: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub ghq_clone_layout: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_generation_model_selection:
        Option<ClientServerSettingsPatchTextGenerationModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub thread_title_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub branch_naming_mode: Option<BranchNamingMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_prefix: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub branch_name_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub remove_agent_credits_on_merge: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writing_style: Option<ClientServerSettingsPatchSourceControlWritingStyle>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_writer_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_guides_enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub review_guide_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub review_guide_instructions: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pull_request_merge_method: Option<Option<PullRequestMergeMethod>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub observability: Option<ClientServerSettingsPatchObservability>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub source_control_hosts: Option<IndexMap<String, IndexMap<String, Value>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub offered_source_control_providers: Option<IndexMap<String, bool>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub provider_instances: Option<IndexMap<ProviderInstanceId, ProviderInstanceConfig>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub usage_limit_sources: Option<IndexMap<UsageLimitSourceId, Option<UsageLimitSourceConfig>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub text_generators:
        Option<IndexMap<ProviderInstanceId, Option<ClientServerSettingsPatchTextGeneratorsValue>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub secret_providers:
        Option<IndexMap<SecretProviderId, Option<ClientServerSettingsPatchSecretProvidersValue>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub usage_history_retention_days: Option<ServerSettingsFullWireUsageHistoryRetentionDays>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_option_usage_mod"
    )]
    pub usage_price_overrides: Option<IndexMap<String, Option<UsageModelPriceOverride>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_option_string"
    )]
    pub usage_model_aliases: Option<IndexMap<String, Option<String>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_option_mcp_serve"
    )]
    pub mcp_servers: Option<IndexMap<String, Option<McpServerConfig>>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub remove_project_mcp_server: Option<ClientServerSettingsPatchRemoveProjectMcpServer>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string_2"
    )]
    pub disabled_skills: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct ServerSettingsUpdateResult {
    #[serde(default)]
    pub favorites: Option<Vec<ModelFavorite>>,
    #[serde(default)]
    pub provider_model_preferences:
        Option<IndexMap<ProviderInstanceId, ServerSettingsFullWireProviderModelPreferencesValue>>,
    #[serde(default)]
    pub worktree_cleanup: Option<ServerSettingsFullWireWorktreeCleanup>,
    #[serde(
        default = "default_server_settings_full_wire_storage_cleanup",
        deserialize_with = "de_null_default_storage_cleanup_settings"
    )]
    pub storage_cleanup: StorageCleanupSettings,
    #[serde(default, deserialize_with = "de_string")]
    pub worktrees_directory: String,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub fast_worktree_checkout: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub delete_old_tool_calls: bool,
    #[serde(default, deserialize_with = "de_vec_string")]
    pub previous_worktrees_directories: Vec<String>,
    #[serde(
        default = "default_server_settings_full_wire_response_streaming_mode",
        deserialize_with = "de_null_default_response_streaming_mode"
    )]
    pub response_streaming_mode: ResponseStreamingMode,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enable_provider_update_checks: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub auto_update_providers: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub continue_threads_after_server_update: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub keep_awake_while_agents_work: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enable_agent_browser_access: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub enable_preview_tunnel: bool,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_bool"
    )]
    pub project_agent_browser_access_overrides: IndexMap<ProjectId, bool>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub default_auto_pull: bool,
    #[serde(default, deserialize_with = "de_null_default_vec_project_script")]
    pub default_project_scripts: Vec<ProjectScript>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_option_vec_project_"
    )]
    pub project_script_overrides: IndexMap<ProjectId, Option<Vec<ProjectScript>>>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_bool"
    )]
    pub project_auto_pull_overrides: IndexMap<ProjectId, bool>,
    #[serde(default)]
    pub default_model_selection: Option<ModelSelection>,
    #[serde(default)]
    pub fallback_model_selection: Option<ModelSelection>,
    #[serde(
        default = "default_server_settings_full_wire_default_runtime_mode",
        deserialize_with = "de_null_default_runtime_mode"
    )]
    pub default_runtime_mode: RuntimeMode,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_project_id_server_settings_ful"
    )]
    pub project_settings_overrides:
        IndexMap<ProjectId, ServerSettingsFullWireProjectSettingsOverridesValue>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub project_settings_folded: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub enable_agent_device_access: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub enable_device_support: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub device_onboarding_completed: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub github_star_prompt_dismissed: bool,
    #[serde(default, deserialize_with = "de_vec_ssh_device_host_config")]
    pub device_hosts: Vec<SshDeviceHostConfig>,
    #[serde(default, deserialize_with = "de_vec_eas_device_host_config")]
    pub eas_device_hosts: Vec<EasDeviceHostConfig>,
    #[serde(default, deserialize_with = "de_vec_simlock_device_host_config")]
    pub simlock_device_hosts: Vec<SimlockDeviceHostConfig>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub simlock_device_hosts_enabled: bool,
    #[serde(
        default = "default_server_settings_full_wire_sidebar_auto_settle_after_days",
        deserialize_with = "de_option_f64",
        serialize_with = "json::numbers"
    )]
    pub sidebar_auto_settle_after_days: Option<f64>,
    #[serde(
        default = "default_server_settings_full_wire_compact_idle_threads",
        deserialize_with = "de_null_default_server_settings_full_wire_compact_idle_t"
    )]
    pub compact_idle_threads: ServerSettingsFullWireCompactIdleThreads,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub idle_compaction: Option<IdleCompactionMode>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub snooze_limited_threads: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub auto_resume_limited_threads: bool,
    #[serde(
        default = "default_server_settings_full_wire_snooze_presets",
        deserialize_with = "de_vec_snooze_preset_setting"
    )]
    pub snooze_presets: Vec<SnoozePresetSetting>,
    #[serde(default, deserialize_with = "de_null_default_vec_string")]
    pub hidden_thread_tags: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub hide_tagged_threads: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub thread_groups_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub workflows_enabled: bool,
    #[serde(
        default = "default_server_settings_full_wire_workflow_skipped_runs_kept",
        deserialize_with = "de_u64"
    )]
    pub workflow_skipped_runs_kept: u64,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub prompt_suggestions_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub background_compaction_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub mcp_gateway_enabled: bool,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub eager_mcp_servers: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub dismissed_mcp_sign_ins: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_vec_string_2")]
    pub disabled_agent_mcp_servers: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub sidebar_auto_settle_keep_pull_requests: bool,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub sidebar_auto_settle_on_merge: bool,
    #[serde(
        default = "default_server_settings_full_wire_background_activity",
        deserialize_with = "de_null_default_background_activity_settings"
    )]
    pub background_activity: BackgroundActivitySettings,
    #[serde(
        default = "default_server_settings_full_wire_automatic_git_fetch_interval",
        deserialize_with = "de_null_default_duration_millis"
    )]
    pub automatic_git_fetch_interval: DurationMillis,
    #[serde(
        default = "default_server_settings_full_wire_provider_health_refresh_interval",
        deserialize_with = "de_null_default_duration_millis_2"
    )]
    pub provider_health_refresh_interval: DurationMillis,
    #[serde(
        default = "default_server_settings_full_wire_background_activity_profile",
        deserialize_with = "de_null_default_background_activity_profile"
    )]
    pub background_activity_profile: BackgroundActivityProfile,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_theme: String,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_theme_set_at: String,
    #[serde(
        default = "default_server_settings_full_wire_default_appearance",
        deserialize_with = "de_null_default_default_appearance_preference"
    )]
    pub default_appearance: DefaultAppearancePreference,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_appearance_set_at: String,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_string_vec_string"
    )]
    pub default_sidebar_row_layout: IndexMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "de_string_2")]
    pub default_sidebar_row_layout_set_at: String,
    #[serde(
        default,
        deserialize_with = "de_lenient_option_environment_machine_kind"
    )]
    pub environment_icon: Option<EnvironmentMachineKind>,
    #[serde(default, deserialize_with = "de_string_3")]
    pub environment_name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_thread_env_mode"
    )]
    pub default_thread_env_mode: Option<ThreadEnvMode>,
    #[serde(
        default = "default_server_settings_full_wire_enable_provider_update_checks",
        deserialize_with = "de_null_default_bool_2"
    )]
    pub new_worktrees_start_from_origin: bool,
    #[serde(default, deserialize_with = "de_lenient_option_worktree_submodules")]
    pub worktree_submodules: Option<WorktreeSubmodules>,
    #[serde(default, deserialize_with = "de_string")]
    pub add_project_base_directory: String,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub ghq_clone_layout: bool,
    #[serde(
        default = "default_server_settings_full_wire_text_generation_model_selection",
        deserialize_with = "de_null_default_model_selection"
    )]
    pub text_generation_model_selection: ModelSelection,
    #[serde(default, deserialize_with = "de_string")]
    pub thread_title_instructions: String,
    #[serde(
        default = "default_server_settings_full_wire_branch_naming_mode",
        deserialize_with = "de_null_default_branch_naming_mode"
    )]
    pub branch_naming_mode: BranchNamingMode,
    #[serde(
        default = "default_server_settings_full_wire_branch_name_prefix",
        deserialize_with = "de_string_4"
    )]
    pub branch_name_prefix: String,
    #[serde(default, deserialize_with = "de_string")]
    pub branch_name_instructions: String,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub remove_agent_credits_on_merge: bool,
    #[serde(
        default = "default_server_settings_full_wire_source_control_writing_style",
        deserialize_with = "de_null_default_source_control_writing_style_settings"
    )]
    pub source_control_writing_style: SourceControlWritingStyleSettings,
    #[serde(default)]
    pub source_control_writer_model_selection: Option<ModelSelection>,
    #[serde(default, deserialize_with = "de_null_default_bool")]
    pub review_guides_enabled: bool,
    #[serde(default)]
    pub review_guide_model_selection: Option<ModelSelection>,
    #[serde(default, deserialize_with = "de_string")]
    pub review_guide_instructions: String,
    #[serde(default)]
    pub pull_request_merge_method: Option<PullRequestMergeMethod>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_provider_instance_id_provider_"
    )]
    pub provider_instances: IndexMap<ProviderInstanceId, ProviderInstanceConfig>,
    #[serde(
        default = "default_server_settings_full_wire_observability",
        deserialize_with = "de_null_default_observability_settings"
    )]
    pub observability: ObservabilitySettings,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_string_index_map_string_value"
    )]
    pub source_control_hosts: IndexMap<String, IndexMap<String, Value>>,
    #[serde(default, deserialize_with = "de_null_default_index_map_string_bool")]
    pub offered_source_control_providers: IndexMap<String, bool>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_usage_limit_source_id_usage_li"
    )]
    pub usage_limit_sources: IndexMap<UsageLimitSourceId, UsageLimitSourceConfig>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_provider_instance_id_text_gene"
    )]
    pub text_generators: IndexMap<ProviderInstanceId, TextGeneratorConfig>,
    #[serde(
        default,
        deserialize_with = "de_null_default_index_map_secret_provider_id_secret_prov"
    )]
    pub secret_providers: IndexMap<SecretProviderId, SecretProviderConfig>,
    #[serde(
        default = "default_server_settings_full_wire_usage_history_retention_days",
        deserialize_with = "de_null_default_server_settings_full_wire_usage_history_"
    )]
    pub usage_history_retention_days: ServerSettingsFullWireUsageHistoryRetentionDays,
    #[serde(
        default,
        deserialize_with = "de_index_map_string_usage_model_price_overr"
    )]
    pub usage_price_overrides: IndexMap<String, UsageModelPriceOverride>,
    #[serde(default, deserialize_with = "de_index_map_string_string")]
    pub usage_model_aliases: IndexMap<String, String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_lenient_option_usage_model_filter"
    )]
    pub usage_model_filter: Option<UsageModelFilter>,
    #[serde(default, deserialize_with = "de_index_map_string_mcp_server_config")]
    pub mcp_servers: IndexMap<String, McpServerConfig>,
    #[serde(
        default,
        deserialize_with = "de_null_default_vec_codex_mcp_tool_approval"
    )]
    pub codex_mcp_tool_approvals: Vec<CodexMcpToolApproval>,
    #[serde(default, deserialize_with = "de_vec_string_2")]
    pub disabled_skills: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub sparse_wire: Option<lit::True>,
}
wire_form!(
    ServerSettingsUpdateResult,
    wire::SERVER_SETTINGS_UPDATE_RESULT
);
impl Default for ServerSettingsUpdateResult {
    fn default() -> Self {
        Self {
            favorites: None,
            provider_model_preferences: None,
            worktree_cleanup: None,
            storage_cleanup: StorageCleanupSettings {
                worktree_keep_when: WorktreeKeepWhen::UncommittedChanges,
                worktree_after_days: None,
                worktree_settled_after_days: None,
                worktree_on_merge: false,
                worktree_on_delete: false,
                worktree_unchanged: false,
                browser_artifacts_after_days: None,
                logs_after_days: None,
            },
            worktrees_directory: String::new(),
            fast_worktree_checkout: false,
            delete_old_tool_calls: false,
            previous_worktrees_directories: Vec::new(),
            response_streaming_mode: ResponseStreamingMode::Paragraph,
            enable_provider_update_checks: true,
            auto_update_providers: false,
            continue_threads_after_server_update: true,
            keep_awake_while_agents_work: true,
            enable_agent_browser_access: true,
            enable_preview_tunnel: true,
            project_agent_browser_access_overrides: IndexMap::new(),
            default_auto_pull: false,
            default_project_scripts: Vec::new(),
            project_script_overrides: IndexMap::new(),
            project_auto_pull_overrides: IndexMap::new(),
            default_model_selection: None,
            fallback_model_selection: None,
            default_runtime_mode: RuntimeMode::FullAccess,
            project_settings_overrides: IndexMap::new(),
            project_settings_folded: false,
            enable_agent_device_access: false,
            enable_device_support: false,
            device_onboarding_completed: false,
            github_star_prompt_dismissed: false,
            device_hosts: Vec::new(),
            eas_device_hosts: Vec::new(),
            simlock_device_hosts: Vec::new(),
            simlock_device_hosts_enabled: false,
            sidebar_auto_settle_after_days: Some(7.0),
            compact_idle_threads: ServerSettingsFullWireCompactIdleThreads::Flag(false),
            idle_compaction: None,
            snooze_limited_threads: false,
            auto_resume_limited_threads: false,
            snooze_presets: vec![
                SnoozePresetSetting::After(SnoozePresetSettingAfter {
                    kind: lit::After,
                    minutes: 60,
                }),
                SnoozePresetSetting::After(SnoozePresetSettingAfter {
                    kind: lit::After,
                    minutes: 180,
                }),
                SnoozePresetSetting::At(SnoozePresetSettingAt {
                    kind: lit::At,
                    day: SnoozePresetDay::Today,
                    time: "18:00".to_owned(),
                }),
                SnoozePresetSetting::At(SnoozePresetSettingAt {
                    kind: lit::At,
                    day: SnoozePresetDay::Tomorrow,
                    time: "09:00".to_owned(),
                }),
                SnoozePresetSetting::At(SnoozePresetSettingAt {
                    kind: lit::At,
                    day: SnoozePresetDay::Monday,
                    time: "09:00".to_owned(),
                }),
            ],
            hidden_thread_tags: Vec::new(),
            hide_tagged_threads: false,
            thread_groups_enabled: false,
            workflows_enabled: false,
            workflow_skipped_runs_kept: 500,
            prompt_suggestions_enabled: false,
            background_compaction_enabled: false,
            mcp_gateway_enabled: false,
            eager_mcp_servers: Vec::new(),
            dismissed_mcp_sign_ins: Vec::new(),
            disabled_agent_mcp_servers: Vec::new(),
            sidebar_auto_settle_keep_pull_requests: false,
            sidebar_auto_settle_on_merge: true,
            background_activity: BackgroundActivitySettings {
                schema_version: lit::N1,
                profile: BackgroundActivityProfileSelection::Balanced,
                base_profile: None,
                overrides: BackgroundActivityOverrides {
                    automatic_git_fetch_interval: None,
                    provider_health_refresh_interval: None,
                    host_power_monitor_active_interval: None,
                    host_power_monitor_idle_interval: None,
                    pause_when_host_locked: None,
                    pause_when_host_low_power: None,
                    pause_when_client_low_power: None,
                    pause_when_on_battery: None,
                },
            },
            automatic_git_fetch_interval: DurationMillis::from_millis(30000.0),
            provider_health_refresh_interval: DurationMillis::from_millis(300000.0),
            background_activity_profile: BackgroundActivityProfile::Balanced,
            default_theme: String::new(),
            default_theme_set_at: String::new(),
            default_appearance: DefaultAppearancePreference::Empty,
            default_appearance_set_at: String::new(),
            default_sidebar_row_layout: IndexMap::new(),
            default_sidebar_row_layout_set_at: String::new(),
            environment_icon: None,
            environment_name: String::new(),
            default_thread_env_mode: None,
            new_worktrees_start_from_origin: true,
            worktree_submodules: None,
            add_project_base_directory: String::new(),
            ghq_clone_layout: false,
            text_generation_model_selection: ModelSelection {
                instance_id: ProviderInstanceId::trusted("codex"),
                model: "gpt-6-luna".to_owned(),
                options: Some(ProviderOptionSelections(vec![ProviderOptionSelection {
                    id: "reasoningEffort".to_owned(),
                    value: ProviderOptionSelectionValue::Text("low".to_owned()),
                }])),
            },
            thread_title_instructions: String::new(),
            branch_naming_mode: BranchNamingMode::Static,
            branch_name_prefix: "t3".to_owned(),
            branch_name_instructions: String::new(),
            remove_agent_credits_on_merge: false,
            source_control_writing_style: SourceControlWritingStyleSettings {
                mode: SourceControlWritingStyleMode::RepoConventions,
                custom_instructions: String::new(),
                follow_change_request_templates: true,
            },
            source_control_writer_model_selection: None,
            review_guides_enabled: false,
            review_guide_model_selection: None,
            review_guide_instructions: String::new(),
            pull_request_merge_method: None,
            provider_instances: IndexMap::new(),
            observability: ObservabilitySettings {
                otlp_traces_url: String::new(),
                otlp_metrics_url: String::new(),
                otlp_logs_url: String::new(),
            },
            source_control_hosts: IndexMap::new(),
            offered_source_control_providers: IndexMap::new(),
            usage_limit_sources: IndexMap::new(),
            text_generators: IndexMap::new(),
            secret_providers: IndexMap::new(),
            usage_history_retention_days: ServerSettingsFullWireUsageHistoryRetentionDays::Number(
                92,
            ),
            usage_price_overrides: IndexMap::new(),
            usage_model_aliases: IndexMap::new(),
            usage_model_filter: None,
            mcp_servers: IndexMap::new(),
            codex_mcp_tool_approvals: Vec::new(),
            disabled_skills: Vec::new(),
            sparse_wire: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCleanupReport {
    pub trigger: StorageCleanupReportTrigger,
    pub started_at: String,
    pub finished_at: String,
    pub entries: Vec<StorageCleanupReportEntry>,
    pub counts: StorageCleanupReportCounts,
    #[serde(serialize_with = "json::numbers")]
    pub omitted_count: f64,
    #[serde(
        default = "default_storage_cleanup_report_bytes_freed",
        deserialize_with = "de_null_default_f64",
        serialize_with = "json::numbers"
    )]
    pub bytes_freed: f64,
}

string_enum! {
pub enum StorageCleanupReportTrigger {
Automatic = "automatic",
Manual = "manual",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCleanupReportEntry {
    pub kind: StorageCleanupReportEntryKind,
    pub outcome: StorageCleanupReportEntryOutcome,
    pub reason: String,
    #[serde(deserialize_with = "de::required")]
    pub path: Option<String>,
    #[serde(default)]
    pub project_path: Option<String>,
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de::required")]
    pub thread_title: Option<String>,
    #[serde(default, serialize_with = "json::numbers")]
    pub bytes: Option<f64>,
    #[serde(default, serialize_with = "json::numbers")]
    pub files: Option<f64>,
}

string_enum! {
pub enum StorageCleanupReportEntryKind {
Worktree = "worktree",
BrowserArtifacts = "browser-artifacts",
Logs = "logs",
}
}

string_enum! {
pub enum StorageCleanupReportEntryOutcome {
Removed = "removed",
Kept = "kept",
Failed = "failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCleanupReportCounts {
    #[serde(serialize_with = "json::numbers")]
    pub removed: f64,
    #[serde(serialize_with = "json::numbers")]
    pub kept: f64,
    #[serde(serialize_with = "json::numbers")]
    pub failed: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextGeneratorError {
    #[serde(rename = "_tag")]
    pub tag: lit::TextGeneratorError,
    pub detail: String,
}

pub type AppearanceContrast = u64;

pub type BrowserCustomSearchUrl = String;

pub type CodeFontSize = u64;

pub type DefaultThemePreference = String;

pub type FontFamilyPreference = String;

pub type GlassOpacity = u64;

pub type InterfaceFontSize = u64;

pub type LoadBalancingWeights = IndexMap<String, u64>;

pub type ModelFavorites = Vec<ModelFavorite>;

pub type PanelAnimationDurationMs = u64;

pub type PromptFontSize = u64;

pub type ProviderModelPreferences =
    IndexMap<ProviderInstanceId, ServerSettingsFullWireProviderModelPreferencesValue>;

pub type SecretProviderLabel = String;

pub type SidebarAutoSettleAfterDays = f64;

pub type SnoozePresetSettings = Vec<SnoozePresetSetting>;

pub type SourceControlHostSettings = IndexMap<String, Value>;

pub type SparseServerSettings = IndexMap<String, Value>;

pub type TerminalFontSize = u64;

pub type WorktreeCleanup = Option<ServerSettingsFullWireWorktreeCleanup>;

fn default_server_settings_full_wire_storage_cleanup() -> StorageCleanupSettings {
    StorageCleanupSettings {
        worktree_keep_when: WorktreeKeepWhen::UncommittedChanges,
        worktree_after_days: None,
        worktree_settled_after_days: None,
        worktree_on_merge: false,
        worktree_on_delete: false,
        worktree_unchanged: false,
        browser_artifacts_after_days: None,
        logs_after_days: None,
    }
}

fn de_null_default_storage_cleanup_settings<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<StorageCleanupSettings, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_server_settings_full_wire_storage_cleanup))
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_vec_string(v: &mut [String]) -> check::Checked {
    for x0 in v.iter_mut() {
        check::text(x0, &[Rule::Trim])?;
    }
    Ok(())
}

fn de_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value: Vec<_> = Option::deserialize(d)?.unwrap_or_default();
    check_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_server_settings_full_wire_response_streaming_mode() -> ResponseStreamingMode {
    ResponseStreamingMode::Paragraph
}

fn de_null_default_response_streaming_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ResponseStreamingMode, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_response_streaming_mode))
}

fn default_server_settings_full_wire_enable_provider_update_checks() -> bool {
    true
}

fn de_null_default_bool_2<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_enable_provider_update_checks))
}

fn de_null_default_index_map_project_id_bool<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<ProjectId, bool>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_vec_project_script<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ProjectScript>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_index_map_project_id_option_vec_project_<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<ProjectId, Option<Vec<ProjectScript>>>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn default_server_settings_full_wire_default_runtime_mode() -> RuntimeMode {
    RuntimeMode::FullAccess
}

fn de_null_default_runtime_mode<'de, D: Deserializer<'de>>(d: D) -> Result<RuntimeMode, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_default_runtime_mode))
}

fn de_null_default_index_map_project_id_server_settings_ful<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<ProjectId, ServerSettingsFullWireProjectSettingsOverridesValue>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_vec_ssh_device_host_config(v: &mut [SshDeviceHostConfig]) -> check::Checked {
    custom::unique_ids(v.iter().map(|h| h.id.as_str()))?;
    Ok(())
}

fn de_vec_ssh_device_host_config<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<SshDeviceHostConfig>, D::Error> {
    let mut value: Vec<_> = Option::deserialize(d)?.unwrap_or_default();
    check_vec_ssh_device_host_config(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_eas_device_host_config(v: &mut [EasDeviceHostConfig]) -> check::Checked {
    custom::unique_ids(v.iter().map(|h| h.id.as_str()))?;
    Ok(())
}

fn de_vec_eas_device_host_config<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<EasDeviceHostConfig>, D::Error> {
    let mut value: Vec<_> = Option::deserialize(d)?.unwrap_or_default();
    check_vec_eas_device_host_config(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_vec_simlock_device_host_config(v: &mut [SimlockDeviceHostConfig]) -> check::Checked {
    custom::unique_ids(v.iter().map(|h| h.id.as_str()))?;
    Ok(())
}

fn de_vec_simlock_device_host_config<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<SimlockDeviceHostConfig>, D::Error> {
    let mut value: Vec<_> = Option::deserialize(d)?.unwrap_or_default();
    check_vec_simlock_device_host_config(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_server_settings_full_wire_sidebar_auto_settle_after_days() -> Option<f64> {
    Some(7.0)
}

fn check_option_f64(v: &mut Option<f64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::num(*x0, &[Rule::Ge(1.0), Rule::Le(90.0)])?;
    }
    Ok(())
}

fn de_option_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let mut value = <Option<f64>>::deserialize(d)?;
    check_option_f64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_server_settings_full_wire_compact_idle_threads()
-> ServerSettingsFullWireCompactIdleThreads {
    ServerSettingsFullWireCompactIdleThreads::Flag(false)
}

fn de_null_default_server_settings_full_wire_compact_idle_t<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ServerSettingsFullWireCompactIdleThreads, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_compact_idle_threads))
}

fn default_server_settings_full_wire_snooze_presets() -> Vec<SnoozePresetSetting> {
    vec![
        SnoozePresetSetting::After(SnoozePresetSettingAfter {
            kind: lit::After,
            minutes: 60,
        }),
        SnoozePresetSetting::After(SnoozePresetSettingAfter {
            kind: lit::After,
            minutes: 180,
        }),
        SnoozePresetSetting::At(SnoozePresetSettingAt {
            kind: lit::At,
            day: SnoozePresetDay::Today,
            time: "18:00".to_owned(),
        }),
        SnoozePresetSetting::At(SnoozePresetSettingAt {
            kind: lit::At,
            day: SnoozePresetDay::Tomorrow,
            time: "09:00".to_owned(),
        }),
        SnoozePresetSetting::At(SnoozePresetSettingAt {
            kind: lit::At,
            day: SnoozePresetDay::Monday,
            time: "09:00".to_owned(),
        }),
    ]
}

fn check_vec_snooze_preset_setting(v: &mut [SnoozePresetSetting]) -> check::Checked {
    check::max_items(v.len(), 8)?;
    Ok(())
}

fn de_vec_snooze_preset_setting<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<SnoozePresetSetting>, D::Error> {
    let mut value =
        Option::deserialize(d)?.unwrap_or_else(default_server_settings_full_wire_snooze_presets);
    check_vec_snooze_preset_setting(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<de::Readable<String>>::deserialize(d)?
        .map(|v| v.0)
        .unwrap_or_default())
}

fn default_server_settings_full_wire_workflow_skipped_runs_kept() -> u64 {
    500
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(10000.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_workflow_skipped_runs_kept);
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_vec_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn default_server_settings_full_wire_background_activity() -> BackgroundActivitySettings {
    BackgroundActivitySettings {
        schema_version: lit::N1,
        profile: BackgroundActivityProfileSelection::Balanced,
        base_profile: None,
        overrides: BackgroundActivityOverrides {
            automatic_git_fetch_interval: None,
            provider_health_refresh_interval: None,
            host_power_monitor_active_interval: None,
            host_power_monitor_idle_interval: None,
            pause_when_host_locked: None,
            pause_when_host_low_power: None,
            pause_when_client_low_power: None,
            pause_when_on_battery: None,
        },
    }
}

fn de_null_default_background_activity_settings<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BackgroundActivitySettings, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_background_activity))
}

fn default_server_settings_full_wire_automatic_git_fetch_interval() -> DurationMillis {
    DurationMillis::from_millis(30000.0)
}

fn de_null_default_duration_millis<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<DurationMillis, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_automatic_git_fetch_interval))
}

fn default_server_settings_full_wire_provider_health_refresh_interval() -> DurationMillis {
    DurationMillis::from_millis(300000.0)
}

fn de_null_default_duration_millis_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<DurationMillis, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_provider_health_refresh_interval))
}

fn default_server_settings_full_wire_background_activity_profile() -> BackgroundActivityProfile {
    BackgroundActivityProfile::Balanced
}

fn de_null_default_background_activity_profile<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BackgroundActivityProfile, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_background_activity_profile))
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(64)])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_server_settings_full_wire_default_appearance() -> DefaultAppearancePreference {
    DefaultAppearancePreference::Empty
}

fn de_null_default_default_appearance_preference<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<DefaultAppearancePreference, D::Error> {
    Ok(
        Option::deserialize(d)?
            .unwrap_or_else(default_server_settings_full_wire_default_appearance),
    )
}

fn de_null_default_index_map_string_vec_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, Vec<String>>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_lenient_option_environment_machine_kind<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<EnvironmentMachineKind>, D::Error> {
    de::lenient(d, |_| Ok(()))
}

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::Max(64)])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_lenient_option_thread_env_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<ThreadEnvMode>, D::Error> {
    de::lenient(d, |_| Ok(()))
}

fn de_lenient_option_worktree_submodules<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<WorktreeSubmodules>, D::Error> {
    de::lenient(d, |_| Ok(()))
}

fn default_server_settings_full_wire_text_generation_model_selection() -> ModelSelection {
    ModelSelection {
        instance_id: ProviderInstanceId::trusted("codex"),
        model: "gpt-6-luna".to_owned(),
        options: Some(ProviderOptionSelections(vec![ProviderOptionSelection {
            id: "reasoningEffort".to_owned(),
            value: ProviderOptionSelectionValue::Text("low".to_owned()),
        }])),
    }
}

fn de_null_default_model_selection<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ModelSelection, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_text_generation_model_selection))
}

fn default_server_settings_full_wire_branch_naming_mode() -> BranchNamingMode {
    BranchNamingMode::Static
}

fn de_null_default_branch_naming_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BranchNamingMode, D::Error> {
    Ok(
        Option::deserialize(d)?
            .unwrap_or_else(default_server_settings_full_wire_branch_naming_mode),
    )
}

fn default_server_settings_full_wire_branch_name_prefix() -> String {
    "t3".to_owned()
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_branch_name_prefix);
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_server_settings_full_wire_source_control_writing_style()
-> SourceControlWritingStyleSettings {
    SourceControlWritingStyleSettings {
        mode: SourceControlWritingStyleMode::RepoConventions,
        custom_instructions: String::new(),
        follow_change_request_templates: true,
    }
}

fn de_null_default_source_control_writing_style_settings<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<SourceControlWritingStyleSettings, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_source_control_writing_style))
}

fn de_null_default_index_map_provider_instance_id_provider_<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<ProviderInstanceId, ProviderInstanceConfig>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn default_server_settings_full_wire_observability() -> ObservabilitySettings {
    ObservabilitySettings {
        otlp_traces_url: String::new(),
        otlp_metrics_url: String::new(),
        otlp_logs_url: String::new(),
    }
}

fn de_null_default_observability_settings<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ObservabilitySettings, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_server_settings_full_wire_observability))
}

fn de_null_default_index_map_string_index_map_string_value<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, IndexMap<String, Value>>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_index_map_string_bool<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, bool>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_index_map_usage_limit_source_id_usage_li<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<UsageLimitSourceId, UsageLimitSourceConfig>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_index_map_provider_instance_id_text_gene<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<ProviderInstanceId, TextGeneratorConfig>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_index_map_secret_provider_id_secret_prov<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<SecretProviderId, SecretProviderConfig>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn default_server_settings_full_wire_usage_history_retention_days()
-> ServerSettingsFullWireUsageHistoryRetentionDays {
    ServerSettingsFullWireUsageHistoryRetentionDays::Number(92)
}

fn de_null_default_server_settings_full_wire_usage_history_<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ServerSettingsFullWireUsageHistoryRetentionDays, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_server_settings_full_wire_usage_history_retention_days))
}

fn check_index_map_string_usage_model_price_overr(
    v: &mut IndexMap<String, UsageModelPriceOverride>,
) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_index_map_string_usage_model_price_overr<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, UsageModelPriceOverride>, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_index_map_string_usage_model_price_overr(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_index_map_string_string(v: &mut IndexMap<String, String>) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank])?;
    for x0 in v.values_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_index_map_string_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, String>, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_index_map_string_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_lenient_option_usage_model_filter<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<UsageModelFilter>, D::Error> {
    de::lenient(d, |_| Ok(()))
}

fn check_index_map_string_mcp_server_config(
    v: &mut IndexMap<String, McpServerConfig>,
) -> check::Checked {
    check::map_keys(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(48),
            Rule::Pattern("^[a-z][a-z0-9_-]*$"),
            Rule::Custom(custom::mcp_server_name),
        ],
    )?;
    Ok(())
}

fn de_index_map_string_mcp_server_config<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, McpServerConfig>, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_index_map_string_mcp_server_config(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_vec_codex_mcp_tool_approval<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<CodexMcpToolApproval>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_vec_string_2(v: &mut Vec<String>) -> check::Checked {
    v.retain_mut(|x| check::text(x, &[Rule::Trim, Rule::NonBlank]).is_ok());
    Ok(())
}

fn de_vec_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = Option::<de::Readable<String>>::deserialize(d)?
        .map(|v| v.0)
        .unwrap_or_default();
    check_vec_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string_4_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_worktree_cleanup_rules_worktree_keep_when() -> WorktreeKeepWhen {
    WorktreeKeepWhen::UncommittedChanges
}

fn de_null_default_worktree_keep_when<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<WorktreeKeepWhen, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_worktree_cleanup_rules_worktree_keep_when))
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(3650.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(3650.0)])?;
    }
    Ok(())
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_f64(v: &mut Option<Option<f64>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::num(*x1, &[Rule::Ge(1.0), Rule::Le(90.0)])?;
    }
    Ok(())
}

fn de_option_option_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<f64>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_f64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_index_map_string_mcp_server_project_over(
    v: &mut IndexMap<String, McpServerProjectOverride>,
) -> check::Checked {
    check::map_keys(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(48),
            Rule::Pattern("^[a-z][a-z0-9_-]*$"),
            Rule::Custom(custom::mcp_server_name),
        ],
    )?;
    Ok(())
}

fn de_lenient_option_index_map_string_mcp_server_proje<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, McpServerProjectOverride>>, D::Error> {
    de::lenient(d, check_index_map_string_mcp_server_project_over)
}

fn check_index_map_string_bool(v: &mut IndexMap<String, bool>) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_lenient_option_index_map_string_bool<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, bool>>, D::Error> {
    de::lenient(d, check_index_map_string_bool)
}

fn default_source_control_writing_style_settings_mode() -> SourceControlWritingStyleMode {
    SourceControlWritingStyleMode::RepoConventions
}

fn de_null_default_source_control_writing_style_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<SourceControlWritingStyleMode, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_source_control_writing_style_settings_mode))
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(43200.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_5(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Pattern("^([01][0-9]|2[0-3]):[0-5][0-9]$")])?;
    Ok(())
}

fn de_string_5<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_background_activity_settings_schema_version() -> lit::N1 {
    lit::N1
}

fn de_null_default_n1<'de, D: Deserializer<'de>>(d: D) -> Result<lit::N1, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_background_activity_settings_schema_version))
}

fn default_background_activity_settings_profile() -> BackgroundActivityProfileSelection {
    BackgroundActivityProfileSelection::Balanced
}

fn de_null_default_background_activity_profile_selection<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BackgroundActivityProfileSelection, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_background_activity_settings_profile))
}

fn default_background_activity_settings_overrides() -> BackgroundActivityOverrides {
    BackgroundActivityOverrides {
        automatic_git_fetch_interval: None,
        provider_health_refresh_interval: None,
        host_power_monitor_active_interval: None,
        host_power_monitor_idle_interval: None,
        pause_when_host_locked: None,
        pause_when_host_low_power: None,
        pause_when_client_low_power: None,
        pause_when_on_battery: None,
    }
}

fn de_null_default_background_activity_overrides<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BackgroundActivityOverrides, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_background_activity_settings_overrides))
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_usage_limit_source_config_management_key() -> SettingsSecretValue {
    SettingsSecretValue::Text(String::new())
}

fn de_null_default_settings_secret_value<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<SettingsSecretValue, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_usage_limit_source_config_management_key))
}

fn check_string_6(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(2048),
            Rule::Custom(custom::api_base_url),
        ],
    )?;
    Ok(())
}

fn de_string_6<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_6(&mut value).map_err(D::Error::custom)?;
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

fn check_f64(v: &mut f64) -> check::Checked {
    check::num(*v, &[Rule::Ge(0.0)])?;
    Ok(())
}

fn de_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let mut value = <f64>::deserialize(d)?;
    check_f64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_f64_2(v: &mut Option<f64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::num(*x0, &[Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_f64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_f64_2(&mut value).map_err(D::Error::custom)?;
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
    let mut value = de::some(d)?;
    check_option_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_antigravity_settings_auth_method() -> AntigravityAuthMethod {
    AntigravityAuthMethod::OauthPersonal
}

fn de_null_default_antigravity_auth_method<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<AntigravityAuthMethod, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_antigravity_settings_auth_method))
}

fn de_null_default_vec_custom_model_setting<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<CustomModelSetting>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn default_claude_settings_binary_path() -> String {
    "claude".to_owned()
}

fn check_string_7(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::OrElse("claude")])?;
    Ok(())
}

fn de_string_7<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_else(default_claude_settings_binary_path);
    check_string_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_string_8(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[Rule::Trim, Rule::Pattern("^(?:|[1-9][0-9]{5}|1000000)$")],
    )?;
    Ok(())
}

fn de_string_8<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_string_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_claude_settings_idle_compaction() -> ClaudeSettingsIdleCompaction {
    ClaudeSettingsIdleCompaction::Default
}

fn de_null_default_claude_settings_idle_compaction<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ClaudeSettingsIdleCompaction, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_claude_settings_idle_compaction))
}

fn check_option_vec_ssh_device_host_config(
    v: &mut Option<Vec<SshDeviceHostConfig>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        custom::unique_ids(x0.iter().map(|h| h.id.as_str()))?;
    }
    Ok(())
}

fn de_option_vec_ssh_device_host_config<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<SshDeviceHostConfig>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_ssh_device_host_config(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_eas_device_host_config(
    v: &mut Option<Vec<EasDeviceHostConfig>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        custom::unique_ids(x0.iter().map(|h| h.id.as_str()))?;
    }
    Ok(())
}

fn de_option_vec_eas_device_host_config<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<EasDeviceHostConfig>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_eas_device_host_config(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_simlock_device_host_config(
    v: &mut Option<Vec<SimlockDeviceHostConfig>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        custom::unique_ids(x0.iter().map(|h| h.id.as_str()))?;
    }
    Ok(())
}

fn de_option_vec_simlock_device_host_config<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<SimlockDeviceHostConfig>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_simlock_device_host_config(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_snooze_preset_setting(
    v: &mut Option<Vec<SnoozePresetSetting>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 8)?;
    }
    Ok(())
}

fn de_option_vec_snooze_preset_setting<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<SnoozePresetSetting>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_snooze_preset_setting(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_3(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(10000.0)])?;
    }
    Ok(())
}

fn de_option_u64_3_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_3(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::Max(64)])?;
    }
    Ok(())
}

fn de_option_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_index_map_string_option_usage_mod(
    v: &mut Option<IndexMap<String, Option<UsageModelPriceOverride>>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::map_keys(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_index_map_string_option_usage_mod<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, Option<UsageModelPriceOverride>>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_index_map_string_option_usage_mod(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_index_map_string_option_string(
    v: &mut Option<IndexMap<String, Option<String>>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::map_keys(x0, &[Rule::Trim, Rule::NonBlank])?;
        for x1 in x0.values_mut() {
            if let Some(x2) = x1.as_mut() {
                check::text(x2, &[Rule::Trim, Rule::NonBlank])?;
            }
        }
    }
    Ok(())
}

fn de_option_index_map_string_option_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, Option<String>>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_index_map_string_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_index_map_string_option_mcp_serve(
    v: &mut Option<IndexMap<String, Option<McpServerConfig>>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::map_keys(
            x0,
            &[
                Rule::Trim,
                Rule::NonBlank,
                Rule::Max(48),
                Rule::Pattern("^[a-z][a-z0-9_-]*$"),
                Rule::Custom(custom::mcp_server_name),
            ],
        )?;
    }
    Ok(())
}

fn de_option_index_map_string_option_mcp_serve<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, Option<McpServerConfig>>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_index_map_string_option_mcp_serve(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_string_2(v: &mut Option<Vec<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        x0.retain_mut(|x| check::text(x, &[Rule::Trim, Rule::NonBlank]).is_ok());
    }
    Ok(())
}

fn de_option_vec_string_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<String>>, D::Error> {
    let mut value = de::some::<D, de::Readable<String>>(d)?.map(|v| v.0);
    check_option_vec_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_vec_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let mut value = <Vec<String>>::deserialize(d)?;
    check_vec_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_u64(v: &mut Option<Option<u64>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::int(*x1, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(3650.0)])?;
    }
    Ok(())
}

fn de_option_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<u64>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_u64_2(v: &mut Option<Option<u64>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::int(*x1, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(3650.0)])?;
    }
    Ok(())
}

fn de_option_option_u64_2<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<u64>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_9(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank, Rule::Max(64)])?;
    Ok(())
}

fn de_string_9<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_10(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(48),
            Rule::Pattern("^[a-z][a-z0-9_-]*$"),
            Rule::Custom(custom::mcp_server_name),
        ],
    )?;
    Ok(())
}

fn de_string_10<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_10(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_notification_mode() -> NotificationMode {
    NotificationMode::Off
}

fn de_null_default_notification_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<NotificationMode, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_notification_mode))
}

fn default_client_settings_schema_diff_color_scheme() -> DiffColorScheme {
    DiffColorScheme::RedGreen
}

fn de_null_default_diff_color_scheme<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<DiffColorScheme, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_diff_color_scheme))
}

fn default_client_settings_schema_chat_width() -> ChatWidth {
    ChatWidth::Comfortable
}

fn de_null_default_chat_width<'de, D: Deserializer<'de>>(d: D) -> Result<ChatWidth, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_chat_width))
}

fn default_client_settings_schema_html_preview_width() -> HtmlPreviewWidth {
    HtmlPreviewWidth::Chat
}

fn de_null_default_html_preview_width<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<HtmlPreviewWidth, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_html_preview_width))
}

fn default_client_settings_schema_effort_display() -> EffortDisplay {
    EffortDisplay::Label
}

fn de_null_default_effort_display<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<EffortDisplay, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_effort_display))
}

fn check_index_map_string_u64(v: &mut IndexMap<String, u64>) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank])?;
    for x0 in v.values_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(100.0)])?;
    }
    Ok(())
}

fn de_index_map_string_u64<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, u64>, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_index_map_string_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_appearance_contrast() -> u64 {
    100
}

fn check_u64_4(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(50.0), Rule::Le(200.0)])?;
    Ok(())
}

fn de_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value =
        Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_appearance_contrast);
    check_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_u64_5(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0), Rule::Le(400.0)])?;
    Ok(())
}

fn de_u64_5<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_u64_5(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_browser_default_viewport() -> PreviewViewportSetting {
    PreviewViewportSetting::Fill(PreviewViewportSettingFill { tag: lit::Fill })
}

fn de_null_default_preview_viewport_setting<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<PreviewViewportSetting, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_browser_default_viewport))
}

fn default_client_settings_schema_browser_default_zoom_factor() -> f64 {
    1.0
}

fn check_f64_2(v: &mut f64) -> check::Checked {
    check::num(
        *v,
        &[Rule::OneOf(&[
            0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0,
            5.0,
        ])],
    )?;
    Ok(())
}

fn de_f64_2<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let mut value = Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_browser_default_zoom_factor);
    check_f64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_browser_default_appearance() -> PreviewAppearancePreference {
    PreviewAppearancePreference::System
}

fn de_null_default_preview_appearance_preference<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<PreviewAppearancePreference, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_browser_default_appearance))
}

fn default_client_settings_schema_browser_recording_frame_rate() -> u64 {
    30
}

fn check_u64_6(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::OneOf(&[30.0, 60.0])])?;
    Ok(())
}

fn de_u64_6<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_browser_recording_frame_rate);
    check_u64_6(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_browser_link_target() -> BrowserLinkTarget {
    BrowserLinkTarget::System
}

fn de_null_default_browser_link_target<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BrowserLinkTarget, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_browser_link_target))
}

fn default_client_settings_schema_browser_search_engine() -> BrowserSearchEngine {
    BrowserSearchEngine::Duckduckgo
}

fn de_null_default_browser_search_engine<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BrowserSearchEngine, D::Error> {
    Ok(
        Option::deserialize(d)?
            .unwrap_or_else(default_client_settings_schema_browser_search_engine),
    )
}

fn check_string_11(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(2048)])?;
    Ok(())
}

fn de_string_11<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_string_11(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_vec_browser_profile<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<BrowserProfile>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn default_client_settings_schema_browser_default_profile_id() -> String {
    "default".to_owned()
}

fn check_string_12(v: &mut String) -> check::Checked {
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

fn de_string_12<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_browser_default_profile_id);
    check_string_12(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_confirm_quit() -> QuitConfirmationMode {
    QuitConfirmationMode::Hold
}

fn de_null_default_quit_confirmation_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<QuitConfirmationMode, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_confirm_quit))
}

fn default_client_settings_schema_diff_layout() -> DiffLayout {
    DiffLayout::Stacked
}

fn de_null_default_diff_layout<'de, D: Deserializer<'de>>(d: D) -> Result<DiffLayout, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_diff_layout))
}

fn default_client_settings_schema_environment_identification_mode() -> EnvironmentIdentificationMode
{
    EnvironmentIdentificationMode::Artwork
}

fn de_null_default_environment_identification_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<EnvironmentIdentificationMode, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_environment_identification_mode))
}

fn default_client_settings_schema_glass_opacity() -> u64 {
    80
}

fn check_u64_7(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(40.0), Rule::Le(100.0)])?;
    Ok(())
}

fn de_u64_7<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value =
        Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_glass_opacity);
    check_u64_7(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_font_size_interface() -> u64 {
    16
}

fn check_u64_8(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(12.0), Rule::Le(20.0)])?;
    Ok(())
}

fn de_u64_8<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value =
        Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_font_size_interface);
    check_u64_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_font_size_prompt() -> u64 {
    14
}

fn de_u64_8_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value =
        Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_font_size_prompt);
    check_u64_8(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_font_size_code() -> u64 {
    13
}

fn check_u64_9(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(10.0), Rule::Le(18.0)])?;
    Ok(())
}

fn de_u64_9<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value =
        Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_font_size_code);
    check_u64_9(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_font_size_terminal() -> u64 {
    12
}

fn check_u64_10(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(8.0), Rule::Le(20.0)])?;
    Ok(())
}

fn de_u64_10<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value =
        Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_font_size_terminal);
    check_u64_10(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_13(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Max(200)])?;
    Ok(())
}

fn de_string_13<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_string_13(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_null_default_vec_model_favorite<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ModelFavorite>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_index_map_provider_instance_id_server_se<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<
    IndexMap<ProviderInstanceId, ServerSettingsFullWireProviderModelPreferencesValue>,
    D::Error,
> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn check_index_map_string_pull_request_merge_meth(
    v: &mut IndexMap<String, PullRequestMergeMethod>,
) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_index_map_string_pull_request_merge_meth<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, PullRequestMergeMethod>, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_index_map_string_pull_request_merge_meth(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_send_shortcut() -> ClientSettingsSchemaSendShortcut {
    ClientSettingsSchemaSendShortcut::Enter
}

fn de_null_default_client_settings_schema_send_shortcut<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ClientSettingsSchemaSendShortcut, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_send_shortcut))
}

fn default_client_settings_schema_follow_up_behavior() -> ClientSettingsSchemaFollowUpBehavior {
    ClientSettingsSchemaFollowUpBehavior::Steer
}

fn de_null_default_client_settings_schema_follow_up_behavio<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ClientSettingsSchemaFollowUpBehavior, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_follow_up_behavior))
}

fn default_client_settings_schema_side_thread_open_target() -> SideThreadOpenTarget {
    SideThreadOpenTarget::Panel
}

fn de_null_default_side_thread_open_target<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<SideThreadOpenTarget, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_side_thread_open_target))
}

fn default_client_settings_schema_file_link_open_target() -> ClientSettingsSchemaFileLinkOpenTarget
{
    ClientSettingsSchemaFileLinkOpenTarget::Dialog
}

fn de_null_default_client_settings_schema_file_link_open_ta<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ClientSettingsSchemaFileLinkOpenTarget, D::Error> {
    Ok(
        Option::deserialize(d)?
            .unwrap_or_else(default_client_settings_schema_file_link_open_target),
    )
}

fn default_client_settings_schema_tool_call_visibility() -> ToolCallVisibility {
    ToolCallVisibility::ShowAll
}

fn de_null_default_tool_call_visibility<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ToolCallVisibility, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_tool_call_visibility))
}

fn default_client_settings_schema_screen_reader_announcements() -> ScreenReaderAnnouncements {
    ScreenReaderAnnouncements::Status
}

fn de_null_default_screen_reader_announcements<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<ScreenReaderAnnouncements, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_screen_reader_announcements))
}

fn default_client_settings_schema_sidebar_project_grouping_mode() -> SidebarProjectGroupingMode {
    SidebarProjectGroupingMode::Repository
}

fn de_null_default_sidebar_project_grouping_mode<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<SidebarProjectGroupingMode, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_sidebar_project_grouping_mode))
}

fn check_index_map_string_sidebar_project_groupin(
    v: &mut IndexMap<String, SidebarProjectGroupingMode>,
) -> check::Checked {
    check::map_keys(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_index_map_string_sidebar_project_groupin<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<IndexMap<String, SidebarProjectGroupingMode>, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_index_map_string_sidebar_project_groupin(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_client_settings_schema_sidebar_project_sort_order() -> SidebarProjectSortOrder {
    SidebarProjectSortOrder::UpdatedAt
}

fn de_null_default_sidebar_project_sort_order<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<SidebarProjectSortOrder, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_sidebar_project_sort_order))
}

fn default_client_settings_schema_sidebar_thread_sort_order() -> SidebarThreadSortOrder {
    SidebarThreadSortOrder::UpdatedAt
}

fn de_null_default_sidebar_thread_sort_order<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<SidebarThreadSortOrder, D::Error> {
    Ok(Option::deserialize(d)?
        .unwrap_or_else(default_client_settings_schema_sidebar_thread_sort_order))
}

fn default_client_settings_schema_timestamp_format() -> TimestampFormat {
    TimestampFormat::Locale
}

fn de_null_default_timestamp_format<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<TimestampFormat, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_timestamp_format))
}

fn default_client_settings_schema_snap_shot_shortcut() -> SnapShotShortcut {
    SnapShotShortcut::Member0(SnapShotShortcutMember0 {
        kind: lit::BothShiftKeys,
    })
}

fn de_null_default_snap_shot_shortcut<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<SnapShotShortcut, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_snap_shot_shortcut))
}

fn default_client_settings_schema_snap_shot_sound() -> SnapShotSound {
    SnapShotSound::SoftPop
}

fn de_null_default_snap_shot_sound<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<SnapShotSound, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_client_settings_schema_snap_shot_sound))
}

fn check_string_14(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Min(1), Rule::Max(64)])?;
    Ok(())
}

fn de_string_14<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_14(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_snap_shot_key_chord(v: &SnapShotKeyChord) -> check::Checked {
    custom::shortcut_modifier(v.meta_key || v.ctrl_key || v.shift_key || v.alt_key || v.mod_key)?;
    Ok(())
}

fn default_codex_settings_binary_path() -> String {
    "codex".to_owned()
}

fn check_string_15(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::OrElse("codex")])?;
    Ok(())
}

fn de_string_15<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_else(default_codex_settings_binary_path);
    check_string_15(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_16(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::TrimCliArgs])?;
    Ok(())
}

fn de_string_16<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = Option::deserialize(d)?.unwrap_or_default();
    check_string_16(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_4(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Max(64)])?;
    }
    Ok(())
}

fn de_option_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_storage_cleanup_report_bytes_freed() -> f64 {
    0.0
}

fn de_null_default_f64<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_storage_cleanup_report_bytes_freed))
}
