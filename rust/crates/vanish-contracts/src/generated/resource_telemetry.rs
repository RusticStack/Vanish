use crate::check::{self, Rule};
use crate::de;
use crate::json;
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
UnknownVanish = "unknown-vanish",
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct HostPressureMacOsMemory {
    #[serde(deserialize_with = "de_u64")]
    pub since: u64,
    #[serde(deserialize_with = "de_option_u64")]
    pub agent_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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
    pub is_vanish_storage: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub is_wsl_drive: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ResourceAttributionSnapshot {
    pub read_at: DateTimeUtc,
    pub entries: Vec<ResourceAttributionEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryGroups {
    pub backend: ResourceTelemetryAggregate,
    pub electron: ResourceTelemetryAggregate,
    pub monitor: ResourceTelemetryAggregate,
    pub all_vanish: ResourceTelemetryAggregate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetrySourceHealth {
    pub status: ResourceTelemetrySourceStatus,
    pub last_sample_at: EffectOption<DateTimeUtc>,
    #[serde(deserialize_with = "de_effect_option_string")]
    pub last_error: EffectOption<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryProcessIdentity {
    #[serde(deserialize_with = "de_u64_2")]
    pub pid: u64,
    #[serde(deserialize_with = "de_u64")]
    pub start_time_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ResourceTelemetryRetryResult {
    pub accepted: bool,
    pub snapshot: ResourceTelemetrySnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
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
