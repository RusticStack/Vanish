//! Types of `packages/contracts/src/model.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum ProviderOptionDescriptorType {
Select = "select",
Boolean = "boolean",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BooleanProviderOptionDescriptor {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub description: Option<String>,
    pub r#type: lit::Boolean,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_value: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<lit::Mode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomModelEntry {
    #[serde(deserialize_with = "de_string")]
    pub slug: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ModelCapabilities>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCapabilities {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_descriptors: Option<Vec<ProviderOptionDescriptor>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub option_profile_id: Option<String>,
}

tagged_union! {
pub enum ProviderOptionDescriptor: "type" {
Select(SelectProviderOptionDescriptor) = Some("select"),
Boolean(BooleanProviderOptionDescriptor) = Some("boolean"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectProviderOptionDescriptor {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub description: Option<String>,
    pub r#type: lit::Select,
    pub options: Vec<ProviderOptionChoice>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub current_value: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_string"
    )]
    pub prompt_injected_values: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<SelectProviderOptionDescriptorRole>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderOptionChoice {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_string")]
    pub label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_default: Option<bool>,
}

string_enum! {
pub enum SelectProviderOptionDescriptorRole {
Reasoning = "reasoning",
Mode = "mode",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CustomModelSetting {
    Text(String),
    CustomModelEntry(CustomModelEntry),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderOptionSelection {
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    pub value: ProviderOptionSelectionValue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProviderOptionSelectionValue {
    #[serde(deserialize_with = "de_string")]
    Text(String),
    Flag(bool),
}

pub type ModelCapabilityProfiles = IndexMap<String, Vec<ProviderOptionDescriptor>>;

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
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = de::some(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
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
