//! Types of `packages/contracts/src/providerInstance.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

string_enum! {
pub enum ProviderUsageAccess {
Allowed = "allowed",
Denied = "denied",
}
}

text_newtype!(
    ProviderInstanceId,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Max(64),
        Rule::Pattern("^[a-zA-Z][a-zA-Z0-9_-]*$")
    ]
);

text_newtype!(
    ProviderDriverKind,
    &[
        Rule::Trim,
        Rule::NonBlank,
        Rule::Max(64),
        Rule::Pattern("^[a-zA-Z][a-zA-Z0-9_-]*$")
    ]
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstanceConfig {
    pub driver: ProviderDriverKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub display_name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub accent_color: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub environment: Option<Vec<ProviderInstanceEnvironmentVariable>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub enabled: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub usage_access: Option<ProviderUsageAccess>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub config: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProviderInstanceMutation {
    Member0(ProviderInstanceMutationMember0),
    Member1(ProviderInstanceMutationMember1),
    Member2(ProviderInstanceMutationMember2),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstanceMutationMember0 {
    pub operation: lit::Create,
    pub instance_id: ProviderInstanceId,
    pub instance: ProviderInstanceConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstanceMutationMember1 {
    pub operation: lit::Upsert,
    pub instance_id: ProviderInstanceId,
    pub instance: ProviderInstanceConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstanceMutationMember2 {
    pub operation: lit::Remove,
    pub instance_id: ProviderInstanceId,
}

pub type ProviderInstanceConfigMap = IndexMap<ProviderInstanceId, ProviderInstanceConfig>;

pub type ProviderInstanceEnvironment = Vec<ProviderInstanceEnvironmentVariable>;

pub type ProviderInstanceEnvironmentVariableName = String;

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
