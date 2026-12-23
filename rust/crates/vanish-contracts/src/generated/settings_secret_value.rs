//! Types of `packages/contracts/src/settingsSecretValue.ts`.

use crate::check::{self, Rule};
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SettingsSecretValue {
    #[serde(deserialize_with = "de_string")]
    Text(String),
    SecretReference(SecretReference),
}

tagged_union! {
pub enum SecretSourceCheckResult: "_tag" {
Resolved(SecretSourceCheckResultResolved) = Some("Resolved"),
Failed(SecretSourceCheckResultFailed) = Some("Failed"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretSourceCheckResultResolved {
    #[serde(rename = "_tag")]
    pub tag: lit::Resolved,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretSourceCheckResultFailed {
    #[serde(rename = "_tag")]
    pub tag: lit::Failed,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSecretUnresolvedError {
    #[serde(rename = "_tag")]
    pub tag: lit::SettingsSecretUnresolvedError,
    pub provider: String,
}

fn check_string(v: &mut String) -> check::Checked {
    check::text(v, &[Rule::Trim])?;
    Ok(())
}

fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
