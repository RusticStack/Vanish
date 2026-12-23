//! Types of `packages/contracts/src/resourceTelemetry.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::json;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum DesktopElectronProcessType {
Browser = "Browser",
Tab = "Tab",
Utility = "Utility",
Zygote = "Zygote",
SandboxHelper = "Sandbox helper",
Gpu = "GPU",
PepperPlugin = "Pepper Plugin",
PepperPluginBroker = "Pepper Plugin Broker",
Unknown = "Unknown",
}
}

string_enum! {
pub enum DesktopUpdateRemoteOutcome {
ReadyToInstall = "ready-to-install",
UpToDate = "up-to-date",
Failed = "failed",
}
}

string_enum! {
pub enum HostPressureKind {
Memory = "memory",
Disk = "disk",
Cpu = "cpu",
Io = "io",
}
}

string_enum! {
pub enum HostPressureLevel {
None = "none",
Elevated = "elevated",
Severe = "severe",
}
}

string_enum! {
pub enum ResourceTelemetryIoSemantics {
Storage = "storage",
Logical = "logical",
AllIo = "all-io",
Unavailable = "unavailable",
}
}

string_enum! {
pub enum ResourceTelemetryProcessCategory {
Server = "server",
ServerChild = "server-child",
ProviderRoot = "provider-root",
TerminalRoot = "terminal-root",
ElectronMain = "electron-main",
ElectronRenderer = "electron-renderer",
ElectronGpu = "electron-gpu",
ElectronUtility = "electron-utility",
ResourceMonitor = "resource-monitor",
UnknownT3 = "unknown-t3",
}
}

string_enum! {
pub enum ResourceTelemetrySourceStatus {
Starting = "starting",
Healthy = "healthy",
Degraded = "degraded",
Unavailable = "unavailable",
Stopped = "stopped",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostPressure {
    pub memory: HostPressureLevel,
    pub cpu: HostPressureLevel,
    pub io: HostPressureLevel,
    pub disk: HostPressureLevel,
    #[serde(deserialize_with = "de_option_u64")]
    pub disk_free_bytes: Option<u64>,
    pub heaviest_agents: Vec<HostPressureAgent>,
    #[serde(
        rename = "macOSMemory",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mac_os_memory: Option<Option<HostPressureMacOsMemory>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub severe_since: Option<HostPressureSevereSince>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostPressureAgent {
    #[serde(deserialize_with = "de::required")]
    pub thread_id: Option<ThreadId>,
    #[serde(deserialize_with = "de_string")]
    pub agent: String,
    #[serde(deserialize_with = "de_u64")]
    pub memory_bytes: u64,
    #[serde(deserialize_with = "de::required", serialize_with = "json::numbers")]
    pub cpu_cores: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostPressureMacOsMemory {
    #[serde(deserialize_with = "de_u64")]
    pub since: u64,
    #[serde(deserialize_with = "de_option_u64")]
    pub agent_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostPressureSevereSince {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub memory: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub disk: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub cpu: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub io: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopElectronProcessMetric {
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub creation_time_ms: u64,
    pub r#type: DesktopElectronProcessType,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub service_name: Option<String>,
    #[serde(serialize_with = "json::numbers")]
    pub cpu_percent: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some",
        serialize_with = "json::numbers"
    )]
    pub cumulative_cpu_seconds: Option<f64>,
    #[serde(serialize_with = "json::numbers")]
    pub idle_wakeups_per_second: f64,
    #[serde(deserialize_with = "de_u64")]
    pub working_set_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub peak_working_set_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopHostTelemetryHello {
    pub version: lit::N1,
    pub r#type: lit::DesktopTelemetryHello,
    #[serde(deserialize_with = "de_u64_2")]
    pub electron_pid: u64,
}

tagged_union! {
pub enum DesktopHostTelemetryMessage: "type" {
DesktopTelemetryHello(DesktopHostTelemetryHello) = Some("desktopTelemetryHello"),
ShellEnvironment(Box<DesktopShellEnvironmentSnapshot>) = Some("shellEnvironment"),
DesktopTelemetry(DesktopHostTelemetrySnapshot) = Some("desktopTelemetry"),
DesktopUpdateStatus(Box<DesktopUpdateStatusReport>) = Some("desktopUpdateStatus"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopShellEnvironmentSnapshot {
    pub version: lit::N1,
    pub r#type: lit::ShellEnvironment,
    pub discovered: bool,
    pub platform: String,
    pub environment: ShellEnvironmentPatch,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellEnvironmentPatch {
    #[serde(
        rename = "PATH",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub path: Option<Option<String>>,
    #[serde(
        rename = "ANDROID_HOME",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub android_home: Option<Option<String>>,
    #[serde(
        rename = "ANDROID_SDK_ROOT",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub android_sdk_root: Option<Option<String>>,
    #[serde(
        rename = "DBUS_SESSION_BUS_ADDRESS",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub dbus_session_bus_address: Option<Option<String>>,
    #[serde(
        rename = "DISPLAY",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub display: Option<Option<String>>,
    #[serde(
        rename = "LANG",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub lang: Option<Option<String>>,
    #[serde(
        rename = "LC_ALL",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub lc_all: Option<Option<String>>,
    #[serde(
        rename = "LC_CTYPE",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub lc_ctype: Option<Option<String>>,
    #[serde(
        rename = "SSH_AUTH_SOCK",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub ssh_auth_sock: Option<Option<String>>,
    #[serde(
        rename = "HOMEBREW_PREFIX",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub homebrew_prefix: Option<Option<String>>,
    #[serde(
        rename = "HOMEBREW_CELLAR",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub homebrew_cellar: Option<Option<String>>,
    #[serde(
        rename = "HOMEBREW_REPOSITORY",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub homebrew_repository: Option<Option<String>>,
    #[serde(
        rename = "XDG_CONFIG_HOME",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub xdg_config_home: Option<Option<String>>,
    #[serde(
        rename = "XDG_CURRENT_DESKTOP",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub xdg_current_desktop: Option<Option<String>>,
    #[serde(
        rename = "XDG_DATA_HOME",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub xdg_data_home: Option<Option<String>>,
    #[serde(
        rename = "XDG_RUNTIME_DIR",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub xdg_runtime_dir: Option<Option<String>>,
    #[serde(
        rename = "XDG_SESSION_DESKTOP",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub xdg_session_desktop: Option<Option<String>>,
    #[serde(
        rename = "XDG_SESSION_TYPE",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub xdg_session_type: Option<Option<String>>,
    #[serde(
        rename = "WAYLAND_DISPLAY",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub wayland_display: Option<Option<String>>,
    #[serde(
        rename = "SSL_CERT_FILE",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub ssl_cert_file: Option<Option<String>>,
    #[serde(
        rename = "SSL_CERT_DIR",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub ssl_cert_dir: Option<Option<String>>,
    #[serde(
        rename = "NODE_EXTRA_CA_CERTS",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub node_extra_ca_certs: Option<Option<String>>,
    #[serde(
        rename = "DO_NOT_TRACK",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub do_not_track: Option<Option<String>>,
    #[serde(
        rename = "T3CODE_FEATURE_FLAGS",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub t3_code_feature_flags: Option<Option<String>>,
    #[serde(
        rename = "T3CODE_RELEASE_BASE_URL",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub t3_code_release_base_url: Option<Option<String>>,
    #[serde(
        rename = "__MISE_DIFF",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub mise_diff: Option<Option<String>>,
    #[serde(
        rename = "JAVA_HOME",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub java_home: Option<Option<String>>,
    #[serde(
        rename = "PNPM_HOME",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pnpm_home: Option<Option<String>>,
    #[serde(
        rename = "AZURE_CONFIG_DIR",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub azure_config_dir: Option<Option<String>>,
    #[serde(
        rename = "GH_CONFIG_DIR",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub gh_config_dir: Option<Option<String>>,
    #[serde(
        rename = "GLAB_CONFIG_DIR",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub glab_config_dir: Option<Option<String>>,
    #[serde(
        rename = "FNM_DIR",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub fnm_dir: Option<Option<String>>,
    #[serde(
        rename = "FNM_MULTISHELL_PATH",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub fnm_multishell_path: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopHostTelemetrySnapshot {
    pub version: lit::N1,
    pub r#type: lit::DesktopTelemetry,
    #[serde(deserialize_with = "de_u64")]
    pub sequence: u64,
    #[serde(deserialize_with = "de_u64")]
    pub sampled_at_unix_ms: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub electron_pid: u64,
    pub power: DesktopHostTelemetrySnapshotPower,
    #[serde(deserialize_with = "de::required", serialize_with = "json::numbers")]
    pub speed_limit_percent: Option<f64>,
    pub electron_processes: Vec<DesktopElectronProcessMetric>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopHostTelemetrySnapshotPower {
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
pub struct DesktopUpdateStatusReport {
    pub version: lit::N1,
    pub r#type: lit::DesktopUpdateStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub request_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub prepared_request_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub outcome: Option<DesktopUpdateRemoteOutcome>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub reason: Option<String>,
    pub state: DesktopUpdateStateSchema,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopTelemetryCancelDesktopUpdate {
    pub version: lit::N1,
    pub r#type: lit::CancelDesktopUpdate,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopTelemetryCommitDesktopUpdate {
    pub version: lit::N1,
    pub r#type: lit::CommitDesktopUpdate,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
}

tagged_union! {
pub enum DesktopTelemetryControlMessage: "type" {
ServerReady(DesktopTelemetryServerReady) = Some("serverReady"),
RevealItemInFolder(DesktopTelemetryRevealItemInFolder) = Some("revealItemInFolder"),
SetDiagnosticsDemand(DesktopTelemetrySetDiagnosticsDemand) = Some("setDiagnosticsDemand"),
SetHostPowerIntervals(DesktopTelemetrySetHostPowerIntervals) = Some("setHostPowerIntervals"),
RequestDesktopUpdate(DesktopTelemetryRequestDesktopUpdate) = Some("requestDesktopUpdate"),
CommitDesktopUpdate(DesktopTelemetryCommitDesktopUpdate) = Some("commitDesktopUpdate"),
CancelDesktopUpdate(DesktopTelemetryCancelDesktopUpdate) = Some("cancelDesktopUpdate"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopTelemetryServerReady {
    pub version: lit::N1,
    pub r#type: lit::ServerReady,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopTelemetryRevealItemInFolder {
    pub version: lit::N1,
    pub r#type: lit::RevealItemInFolder,
    #[serde(deserialize_with = "de_string_2")]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopTelemetrySetDiagnosticsDemand {
    pub version: lit::N1,
    pub r#type: lit::SetDiagnosticsDemand,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopTelemetrySetHostPowerIntervals {
    pub version: lit::N1,
    pub r#type: lit::SetHostPowerIntervals,
    #[serde(deserialize_with = "de_u64_2")]
    pub active_interval_ms: u64,
    #[serde(deserialize_with = "de_u64_2")]
    pub idle_interval_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopTelemetryRequestDesktopUpdate {
    pub version: lit::N1,
    pub r#type: lit::RequestDesktopUpdate,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub channel: Option<DesktopUpdateChannelSchema>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub target_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostDiskSnapshot {
    #[serde(deserialize_with = "de_string_3")]
    pub mount: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub label: Option<String>,
    #[serde(deserialize_with = "de_u64")]
    pub free_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub total_bytes: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub is_t3_storage: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub is_wsl_drive: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostResourcesSnapshot {
    #[serde(deserialize_with = "de_u64")]
    pub sampled_at: u64,
    #[serde(deserialize_with = "de_option_f64", serialize_with = "json::numbers")]
    pub cpu_utilization: Option<f64>,
    #[serde(deserialize_with = "de_u64")]
    pub cpu_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub available_memory_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub total_memory_bytes: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub disk_free_bytes: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_u64"
    )]
    pub disk_total_bytes: Option<Option<u64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub disks: Option<Vec<HostDiskSnapshot>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceAttributionEntry {
    #[serde(deserialize_with = "de_string")]
    pub component: String,
    #[serde(deserialize_with = "de_string")]
    pub operation: String,
    #[serde(deserialize_with = "de_u64")]
    pub logical_read_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub logical_write_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceAttributionSnapshot {
    pub read_at: DateTimeUtc,
    pub entries: Vec<ResourceAttributionEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorCapabilities {
    pub cumulative_cpu_time: bool,
    pub current_cpu_percent: bool,
    pub resident_memory: bool,
    pub virtual_memory: bool,
    pub io_bytes: bool,
    pub process_start_time: bool,
    pub process_tree: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub process_identities: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub process_footprints: Option<bool>,
}

tagged_union! {
pub enum ResourceMonitorCommand: "type" {
Configure(ResourceMonitorConfigureCommand) = Some("configure"),
SetExternalProcesses(ResourceMonitorSetExternalProcessesCommand) = Some("setExternalProcesses"),
SetSampleInterval(ResourceMonitorSetSampleIntervalCommand) = Some("setSampleInterval"),
SetStreaming(ResourceMonitorSetStreamingCommand) = Some("setStreaming"),
SampleNow(ResourceMonitorSampleNowCommand) = Some("sampleNow"),
ProcessTable(ResourceMonitorProcessTableCommand) = Some("processTable"),
ReadHistory(ResourceMonitorReadHistoryCommand) = Some("readHistory"),
MemoryPressure(ResourceMonitorMemoryPressureCommand) = Some("memoryPressure"),
Shutdown(ResourceMonitorShutdownCommand) = Some("shutdown"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorConfigureCommand {
    pub version: lit::N3,
    pub r#type: lit::Configure,
    #[serde(deserialize_with = "de_u64_2")]
    pub root_pid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub sample_interval_ms: u64,
    pub external_processes: Vec<ResourceMonitorExternalProcess>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorExternalProcess {
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub start_time_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorSetExternalProcessesCommand {
    pub version: lit::N3,
    pub r#type: lit::SetExternalProcesses,
    pub processes: Vec<ResourceMonitorExternalProcess>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorSetSampleIntervalCommand {
    pub version: lit::N3,
    pub r#type: lit::SetSampleInterval,
    #[serde(deserialize_with = "de_u64")]
    pub sample_interval_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorSetStreamingCommand {
    pub version: lit::N3,
    pub r#type: lit::SetStreaming,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorSampleNowCommand {
    pub version: lit::N3,
    pub r#type: lit::SampleNow,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorProcessTableCommand {
    pub version: lit::N3,
    pub r#type: lit::ProcessTable,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub identities: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub footprints: Option<bool>,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorReadHistoryCommand {
    pub version: lit::N3,
    pub r#type: lit::ReadHistory,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
    #[serde(deserialize_with = "de_u64")]
    pub window_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorMemoryPressureCommand {
    pub version: lit::N3,
    pub r#type: lit::MemoryPressure,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorShutdownCommand {
    pub version: lit::N3,
    pub r#type: lit::Shutdown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorErrorEvent {
    pub version: lit::N3,
    pub r#type: lit::Error,
    #[serde(deserialize_with = "de_string")]
    pub code: String,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    pub recoverable: bool,
}

tagged_union! {
pub enum ResourceMonitorEvent: "type" {
Hello(ResourceMonitorHelloEvent) = Some("hello"),
Snapshot(ResourceMonitorSnapshotEvent) = Some("snapshot"),
ProcessTable(ResourceMonitorProcessTableEvent) = Some("processTable"),
HistoryChunk(ResourceMonitorHistoryChunkEvent) = Some("historyChunk"),
MemoryPressure(ResourceMonitorMemoryPressureEvent) = Some("memoryPressure"),
Error(ResourceMonitorErrorEvent) = Some("error"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorHelloEvent {
    pub version: lit::N3,
    pub r#type: lit::Hello,
    #[serde(deserialize_with = "de_string")]
    pub sidecar_version: String,
    #[serde(deserialize_with = "de_u64_2")]
    pub sidecar_pid: u64,
    #[serde(deserialize_with = "de_string")]
    pub platform: String,
    #[serde(deserialize_with = "de_string")]
    pub arch: String,
    pub capabilities: ResourceMonitorCapabilities,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorSnapshotEvent {
    pub version: lit::N3,
    pub r#type: lit::Snapshot,
    #[serde(deserialize_with = "de_u64")]
    pub sequence: u64,
    #[serde(deserialize_with = "de_u64")]
    pub sampled_at_unix_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub collection_duration_micros: u64,
    #[serde(deserialize_with = "de_u64")]
    pub scanned_process_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub retained_process_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub inaccessible_process_count: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub request_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub external_processes: Option<Vec<ResourceMonitorExternalProcess>>,
    pub processes: Vec<ResourceMonitorProcessSample>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorProcessSample {
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub ppid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub start_time_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub run_time_ms: u64,
    pub name: String,
    pub command: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub electron_role: Option<ResourceMonitorProcessSampleElectronRole>,
    pub status: String,
    #[serde(serialize_with = "json::numbers")]
    pub cpu_percent: f64,
    #[serde(deserialize_with = "de_u64")]
    pub cpu_time_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub resident_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub virtual_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_read_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_write_bytes: u64,
    pub io_semantics: ResourceMonitorProcessSampleIoSemantics,
}

string_enum! {
pub enum ResourceMonitorProcessSampleElectronRole {
Renderer = "renderer",
Gpu = "gpu",
}
}

string_enum! {
pub enum ResourceMonitorProcessSampleIoSemantics {
Storage = "storage",
AllIo = "all-io",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorProcessTableEvent {
    pub version: lit::N3,
    pub r#type: lit::ProcessTable,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
    pub processes: Vec<ResourceMonitorProcessTableEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorProcessTableEntry {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub pgid: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub start_time_micros: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_2"
    )]
    pub footprint_bytes: Option<u64>,
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub ppid: u64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorHistoryChunkEvent {
    pub version: lit::N3,
    pub r#type: lit::HistoryChunk,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
    pub done: bool,
    pub snapshots: Vec<ResourceMonitorSnapshotEvent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMonitorMemoryPressureEvent {
    pub version: lit::N3,
    pub r#type: lit::MemoryPressure,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
    #[serde(deserialize_with = "de_option_u64_2_2")]
    pub level: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryAggregate {
    #[serde(deserialize_with = "de_u64")]
    pub process_count: u64,
    #[serde(serialize_with = "json::numbers")]
    pub current_cpu_percent: f64,
    #[serde(deserialize_with = "de_u64")]
    pub cpu_time_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub current_rss_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub peak_rss_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_read_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_write_bytes: u64,
    #[serde(serialize_with = "json::numbers")]
    pub io_read_bytes_per_second: f64,
    #[serde(serialize_with = "json::numbers")]
    pub io_write_bytes_per_second: f64,
    #[serde(deserialize_with = "de_u64")]
    pub process_starts: u64,
    #[serde(deserialize_with = "de_u64")]
    pub process_exits: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryGroups {
    pub backend: ResourceTelemetryAggregate,
    pub electron: ResourceTelemetryAggregate,
    pub monitor: ResourceTelemetryAggregate,
    pub all_t3: ResourceTelemetryAggregate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryHealth {
    pub native: ResourceTelemetrySourceHealth,
    pub desktop: ResourceTelemetrySourceHealth,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub sidecar_version: EffectOption<String>,
    #[serde(deserialize_with = "de_effect_option_u64")]
    pub sidecar_pid: EffectOption<u64>,
    #[serde(deserialize_with = "de_u64")]
    pub restart_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub collection_duration_micros: u64,
    #[serde(deserialize_with = "de_u64")]
    pub scanned_process_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub retained_process_count: u64,
    #[serde(deserialize_with = "de_u64")]
    pub inaccessible_process_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetrySourceHealth {
    pub status: ResourceTelemetrySourceStatus,
    pub last_sample_at: EffectOption<DateTimeUtc>,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub last_error: EffectOption<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryHistory {
    pub read_at: DateTimeUtc,
    #[serde(deserialize_with = "de_u64")]
    pub window_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub bucket_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub sample_interval_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub retained_sample_count: u64,
    pub buckets: Vec<ResourceTelemetryHistoryBucket>,
    pub top_processes: Vec<ResourceTelemetryProcessSummary>,
    pub health: ResourceTelemetryHealth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incremental: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryHistoryBucket {
    pub started_at: DateTimeUtc,
    pub ended_at: DateTimeUtc,
    #[serde(serialize_with = "json::numbers")]
    pub avg_cpu_percent: f64,
    #[serde(serialize_with = "json::numbers")]
    pub max_cpu_percent: f64,
    #[serde(deserialize_with = "de_u64")]
    pub max_rss_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_read_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_write_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub max_process_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryProcessSummary {
    pub identity: ResourceTelemetryProcessIdentity,
    #[serde(deserialize_with = "de_u64")]
    pub ppid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub depth: u64,
    pub name: String,
    pub command: String,
    pub category: ResourceTelemetryProcessCategory,
    pub first_seen_at: DateTimeUtc,
    pub last_seen_at: DateTimeUtc,
    #[serde(serialize_with = "json::numbers")]
    pub current_cpu_percent: f64,
    #[serde(serialize_with = "json::numbers")]
    pub avg_cpu_percent: f64,
    #[serde(serialize_with = "json::numbers")]
    pub max_cpu_percent: f64,
    #[serde(deserialize_with = "de_u64")]
    pub cpu_time_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub current_rss_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub peak_rss_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_read_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_write_bytes: u64,
    pub io_semantics: ResourceTelemetryIoSemantics,
    #[serde(deserialize_with = "de_u64")]
    pub sample_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryProcessIdentity {
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub start_time_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryHistoryInput {
    #[serde(deserialize_with = "de_u64")]
    pub window_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub bucket_ms: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64_3"
    )]
    pub since_timestamp: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryProcess {
    pub identity: ResourceTelemetryProcessIdentity,
    #[serde(deserialize_with = "de_u64")]
    pub ppid: u64,
    #[serde(deserialize_with = "de_vec_u64")]
    pub child_pids: Vec<u64>,
    #[serde(deserialize_with = "de_u64")]
    pub depth: u64,
    pub name: String,
    pub command: String,
    pub status: String,
    pub category: ResourceTelemetryProcessCategory,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub electron_type: Option<DesktopElectronProcessType>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub electron_service_name: Option<String>,
    #[serde(serialize_with = "json::numbers")]
    pub cpu_percent: f64,
    #[serde(deserialize_with = "de_u64")]
    pub cpu_time_ms: u64,
    #[serde(deserialize_with = "de_u64")]
    pub resident_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub peak_resident_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub virtual_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_read_bytes: u64,
    #[serde(deserialize_with = "de_u64")]
    pub io_write_bytes: u64,
    #[serde(serialize_with = "json::numbers")]
    pub io_read_bytes_per_second: f64,
    #[serde(serialize_with = "json::numbers")]
    pub io_write_bytes_per_second: f64,
    pub io_semantics: ResourceTelemetryIoSemantics,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some",
        serialize_with = "json::numbers"
    )]
    pub idle_wakeups_per_second: Option<f64>,
    #[serde(deserialize_with = "de_u64")]
    pub run_time_ms: u64,
    pub first_seen_at: DateTimeUtc,
    pub last_seen_at: DateTimeUtc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryRetryResult {
    pub accepted: bool,
    pub snapshot: ResourceTelemetrySnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetrySnapshot {
    pub read_at: DateTimeUtc,
    #[serde(deserialize_with = "de_u64")]
    pub sample_interval_ms: u64,
    pub processes: Vec<ResourceTelemetryProcess>,
    pub groups: ResourceTelemetryGroups,
    pub power: HostPowerSnapshot,
    #[serde(serialize_with = "json::numbers")]
    pub speed_limit_percent: EffectOption<f64>,
    pub attribution: ResourceAttributionSnapshot,
    pub health: ResourceTelemetryHealth,
}

fn check_option_u64(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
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

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::some(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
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

fn check_string_3(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::NonBlank])?;
    Ok(())
}

fn de_string_3<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_f64(v: &mut Option<f64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::num(*x0, &[Rule::Ge(0.0), Rule::Le(1.0)])?;
    }
    Ok(())
}

fn de_option_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_f64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_option_u64(v: &mut Option<Option<u64>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::int(*x1, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    }
    Ok(())
}

fn de_option_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<u64>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_u64_2(v: &mut Option<u64>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    }
    Ok(())
}

fn de_option_u64_2_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = de::required(d)?;
    check_option_u64_2(&mut value).map_err(D::Error::custom)?;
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

fn check_effect_option_u64(v: &mut EffectOption<u64>) -> check::Checked {
    if let Some(x0) = v.0.as_mut() {
        check::int(*x0, &[Rule::SafeInt, Rule::Ge(1.0)])?;
    }
    Ok(())
}

fn de_effect_option_u64<'de, D: Deserializer<'de>>(d: D) -> Result<EffectOption<u64>, D::Error> {
    let mut value = <EffectOption<u64>>::deserialize(d)?;
    check_effect_option_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let mut value = <Option<u64>>::deserialize(d)?;
    check_option_u64(&mut value).map_err(D::Error::custom)?;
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
