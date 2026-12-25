use crate::check::{self, Rule};
use crate::de;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum ManagedPolicyClient {
Desktop = "desktop",
LocalBrowser = "local-browser",
Remote = "remote",
}
}

string_enum! {
pub enum ManagedUpdatesMode {
Auto = "auto",
Off = "off",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ManagedPolicySummary {
    #[serde(deserialize_with = "de_string")]
    pub organization: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub support_url: Option<String>,
    pub locked_settings: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub limits: Option<ManagedPolicySummaryLimits>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ManagedPolicySummaryLimits {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub max_runtime_mode: Option<RuntimeMode>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_managed_policy_client"
    )]
    pub clients: Option<Vec<ManagedPolicyClient>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub webhook_tasks: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub browser_cookie_import: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub preview_tunnel: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub worktree_layout_commands: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub linked_environments: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub providers: Option<ManagedPolicySummaryLimitsProviders>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub updates: Option<ManagedPolicySummaryLimitsUpdates>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ManagedPolicySummaryLimitsProviders {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_provider_driver_kind"
    )]
    pub allowed_drivers: Option<Vec<ProviderDriverKind>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub locked_instance_fields: Option<IndexMap<ProviderDriverKind, Vec<String>>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ManagedPolicySummaryLimitsUpdates {
    pub mode: ManagedUpdatesMode,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub allow_nightly: Option<bool>,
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

fn check_option_vec_managed_policy_client(
    v: &mut Option<Vec<ManagedPolicyClient>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::min_items(x0.len(), 1)?;
    }
    Ok(())
}

fn de_option_vec_managed_policy_client<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ManagedPolicyClient>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_managed_policy_client(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_provider_driver_kind(
    v: &mut Option<Vec<ProviderDriverKind>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::min_items(x0.len(), 1)?;
    }
    Ok(())
}

fn de_option_vec_provider_driver_kind<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ProviderDriverKind>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_vec_provider_driver_kind(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
