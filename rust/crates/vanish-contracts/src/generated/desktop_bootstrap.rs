//! Types of `packages/contracts/src/desktopBootstrap.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBackendBootstrap {
    pub mode: lit::Desktop,
    pub no_browser: bool,
    #[serde(deserialize_with = "de_u64")]
    pub port: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t3_home: Option<String>,
    pub host: String,
    pub desktop_bootstrap_token: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub desktop_bootstrap_secret: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub desktop_readiness_secret: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub shell_environment_prepared: Option<bool>,
    pub tailscale_serve_enabled: bool,
    #[serde(deserialize_with = "de_u64")]
    pub tailscale_serve_port: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otlp_traces_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otlp_metrics_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otlp_logs_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub desktop_telemetry_fd: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub desktop_telemetry_control_fd: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub desktop_app_update: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub desktop_browser_fd: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_u64"
    )]
    pub desktop_browser_control_fd: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub resource_monitor_path: Option<String>,
}

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(1.0), Rule::Le(65535.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
    Ok(value)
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
