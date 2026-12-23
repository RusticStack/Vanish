//! Types of `packages/contracts/src/threadMetadataMcp.ts`.

use crate::check::{self, Rule};
use crate::custom;
use crate::de;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum ThreadMetadataMcpAction {
Rename = "rename",
RegenerateTitle = "regenerate_title",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self")]
#[serde(rename_all = "camelCase")]
pub struct ThreadMetadataMcpUpdateInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    pub action: ThreadMetadataMcpAction,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string_2"
    )]
    pub client_request_id: Option<String>,
}
checked!(
    ThreadMetadataMcpUpdateInput,
    check_thread_metadata_mcp_update_input
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadMetadataMcpUpdateResult {
    pub thread_id: ThreadId,
    pub action: ThreadMetadataMcpAction,
    pub command_id: CommandId,
    #[serde(deserialize_with = "de_u64")]
    pub sequence: u64,
    pub title: String,
    #[serde(deserialize_with = "de::required")]
    pub title_regeneration: Option<ThreadTitleRegeneration>,
    #[serde(deserialize_with = "de::required")]
    pub linked_pull_request: Option<ThreadLinkedPullRequest>,
    pub updated_at: String,
}

fn check_option_string(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(512)])?;
    }
    Ok(())
}

fn de_option_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_string_2(v: &mut Option<String>) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::text(x0, &[Rule::Trim, Rule::NonBlank, Rule::Max(256)])?;
    }
    Ok(())
}

fn de_option_string_2<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let mut value = <Option<String>>::deserialize(d)?;
    check_option_string_2(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_thread_metadata_mcp_update_input(v: &ThreadMetadataMcpUpdateInput) -> check::Checked {
    custom::rename_has_title(&v.action, v.title.is_some())?;
    Ok(())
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
