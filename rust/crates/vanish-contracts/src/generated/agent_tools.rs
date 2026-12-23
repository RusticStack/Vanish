//! Types of `packages/contracts/src/agentTools.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use indexmap::IndexMap;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerProjectOverride {
    #[serde(
        default = "default_mcp_server_project_override_enabled",
        deserialize_with = "de_null_default_bool"
    )]
    pub enabled: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub transport: Option<McpServerTransport>,
}
impl Default for McpServerProjectOverride {
    fn default() -> Self {
        Self {
            enabled: true,
            transport: None,
        }
    }
}

tagged_union! {
pub enum McpServerTransport: "type" {
Stdio(McpStdioTransport) = Some("stdio"),
Http(McpHttpTransport) = Some("http"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStdioTransport {
    pub r#type: lit::Stdio,
    #[serde(deserialize_with = "de_string")]
    pub command: String,
    #[serde(default, deserialize_with = "de_null_default_vec_string")]
    pub args: Vec<String>,
    #[serde(default, deserialize_with = "de_null_default_vec_mcp_server_variable")]
    pub env: Vec<McpServerVariable>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerVariable {
    #[serde(deserialize_with = "de_string")]
    pub name: String,
    #[serde(default, deserialize_with = "de_null_default_string")]
    pub value: String,
    #[serde(default, deserialize_with = "de_null_default_bool_2")]
    pub sensitive: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub value_redacted: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub stored_as: Option<McpServerVariableStoredAs>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerVariableStoredAs {
    #[serde(deserialize_with = "de_string")]
    pub server: String,
    #[serde(deserialize_with = "de_string")]
    pub variable: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpHttpTransport {
    pub r#type: lit::Http,
    #[serde(deserialize_with = "de_string")]
    pub url: String,
    #[serde(default, deserialize_with = "de_null_default_vec_mcp_server_variable")]
    pub headers: Vec<McpServerVariable>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub oauth: Option<McpServerOAuth>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerOAuth {
    #[serde(deserialize_with = "de_string")]
    pub client_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub issuer: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub token_endpoint: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub client_secret: Option<McpServerOAuthClientSecret>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerOAuthClientSecret {
    #[serde(default, deserialize_with = "de_null_default_string")]
    pub value: String,
    #[serde(default, deserialize_with = "de_null_default_bool_2")]
    pub sensitive: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub value_redacted: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub stored_as: Option<McpServerOAuthClientSecretStoredAs>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerOAuthClientSecretStoredAs {
    #[serde(deserialize_with = "de_string")]
    pub server: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    #[serde(
        default = "default_mcp_server_project_override_enabled",
        deserialize_with = "de_null_default_bool"
    )]
    pub enabled: bool,
    pub transport: McpServerTransport,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMcpServer {
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub transport: Option<McpServerTransport>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub unsupported: Option<lit::Sse>,
    pub values_to_enter: Vec<String>,
    pub dropped: Vec<String>,
    pub sources: Vec<AgentMcpServerSource>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMcpServerSource {
    pub agent: String,
    pub driver: ProviderDriverKind,
    pub file: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub disabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMcpServers {
    pub servers: Vec<AgentMcpServer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolsList {
    pub mcp_servers: Vec<AgentToolsMcpServer>,
    pub skills: Vec<AgentToolsSkill>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolsMcpServer {
    #[serde(deserialize_with = "de_string_2")]
    pub name: String,
    pub summary: String,
    pub defined_by: AgentToolsMcpServerDefinedBy,
    pub settings_enabled: bool,
    pub enabled: bool,
}

string_enum! {
pub enum AgentToolsMcpServerDefinedBy {
Settings = "settings",
Project = "project",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolsSkill {
    pub name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub description: Option<String>,
    pub providers: Vec<ProviderInstanceId>,
    pub settings_enabled: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolsListError {
    #[serde(rename = "_tag")]
    pub tag: lit::AgentToolsListError,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub cause: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolsListInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadToolOverrides {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_bool"
    )]
    pub mcp_servers: Option<IndexMap<String, bool>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_index_map_string_bool"
    )]
    pub skills: Option<IndexMap<String, bool>>,
}

pub type DisabledSkills = Vec<String>;

pub type DisabledSkillsProjectOverride = IndexMap<String, bool>;

pub type McpServerProjectOverrides = IndexMap<String, McpServerProjectOverride>;

pub type McpServers = IndexMap<String, McpServerConfig>;

fn default_mcp_server_project_override_enabled() -> bool {
    true
}

fn de_null_default_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(default_mcp_server_project_override_enabled))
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

fn de_null_default_vec_string<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_vec_mcp_server_variable<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<McpServerVariable>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

fn de_null_default_bool_2<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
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

fn de_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let mut value = <String>::deserialize(d)?;
    check_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_index_map_string_bool(v: &mut Option<IndexMap<String, bool>>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::map_keys(x0, &[Rule::Trim, Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_index_map_string_bool<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<IndexMap<String, bool>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_index_map_string_bool(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
