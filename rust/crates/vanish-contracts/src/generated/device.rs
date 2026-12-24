//! Types of `packages/contracts/src/device.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct EasDeviceHostConfig {
    pub kind: lit::Eas,
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub app_id: Option<String>,
    #[serde(default = "default_eas_device_host_config_access_token")]
    pub access_token: SettingsSecretValue,
    #[serde(
        default = "default_eas_device_host_config_max_session_minutes",
        deserialize_with = "de_u64"
    )]
    pub max_session_minutes: u64,
    #[serde(
        default = "default_eas_device_host_config_idle_minutes",
        deserialize_with = "de_u64_2"
    )]
    pub idle_minutes: u64,
    #[serde(
        default = "default_eas_device_host_config_max_concurrent_sessions",
        deserialize_with = "de_u64_3"
    )]
    pub max_concurrent_sessions: u64,
}
checked!(EasDeviceHostConfig, check_eas_device_host_config);

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct SimlockDeviceHostConfig {
    pub kind: lit::Simlock,
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string_2")]
    pub label: String,
    #[serde(deserialize_with = "de_string_4")]
    pub gateway_url: String,
    #[serde(default = "default_eas_device_host_config_access_token")]
    pub agent_token: SettingsSecretValue,
    #[serde(
        default = "default_eas_device_host_config_max_concurrent_sessions",
        deserialize_with = "de_u64_3"
    )]
    pub max_leases: u64,
    #[serde(
        default = "default_simlock_device_host_config_max_lease_minutes",
        deserialize_with = "de_u64_4"
    )]
    pub max_lease_minutes: u64,
}

pub type EasDeviceHostConfigs = Vec<EasDeviceHostConfig>;

pub type SimlockDeviceHostConfigs = Vec<SimlockDeviceHostConfig>;

fn check_string(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Max(128),
            Rule::Pattern("^[a-zA-Z0-9][a-zA-Z0-9_-]*$"),
            Rule::Custom(custom::not_local_host),
        ],
    )?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_string_2(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim, Rule::NonBlank])?;
    Ok(())
}

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_eas_device_host_config_access_token() -> SettingsSecretValue {
    SettingsSecretValue::Text(String::new())
}

fn default_eas_device_host_config_max_session_minutes() -> u64 {
    30
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(115.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_eas_device_host_config_idle_minutes() -> u64 {
    10
}

fn check_u64_2(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(60.0)])?;
    Ok(())
}

fn de_u64_2<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_eas_device_host_config_max_concurrent_sessions() -> u64 {
    2
}

fn check_u64_3(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(20.0)])?;
    Ok(())
}

fn de_u64_3<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_3(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_eas_device_host_config(v: &EasDeviceHostConfig) -> check::Checked {
    custom::idle_below_session(v.idle_minutes, v.max_session_minutes)?;
    Ok(())
}

fn check_string_4(v: &mut String) -> check::Checked {
    check::text(
        v,
        &[
            Rule::Trim,
            Rule::NonBlank,
            Rule::Pattern(
                "^https?://[^\\t\\n\\x0B\\x0C\\r \\x{a0}\\x{1680}\\x{2000}-\\x{200a}\\x{2028}\\x{2029}\\x{202f}\\x{205f}\\x{3000}\\x{feff}/]+/?$",
            ),
        ],
    )?;
    Ok(())
}

fn de_string_4<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn default_simlock_device_host_config_max_lease_minutes() -> u64 {
    60
}

fn check_u64_4(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(5.0), Rule::Le(240.0)])?;
    Ok(())
}

fn de_u64_4<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64_4(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
