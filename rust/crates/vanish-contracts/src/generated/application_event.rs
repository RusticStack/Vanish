//! Types of `packages/contracts/src/applicationEvent.ts`.

use crate::check::{self, Rule};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationEventMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred_turn: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub provider_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_item_id: Option<ProviderItemId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub adapter_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<ApprovalRequestId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingested_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<OrchestrationClientOrigin>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationClientOrigin {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<ClientSurface>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub app_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationProjectCreatedEvent {
    #[serde(deserialize_with = "de_u64")]
    pub sequence: u64,
    pub event_id: EventId,
    pub aggregate_kind: lit::Project,
    pub aggregate_id: ProjectId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub command_id: Option<CommandId>,
    #[serde(deserialize_with = "de::required")]
    pub causation_event_id: Option<EventId>,
    #[serde(deserialize_with = "de::required")]
    pub correlation_id: Option<CommandId>,
    pub metadata: ApplicationEventMetadata,
    pub r#type: lit::ProjectCreated,
    pub payload: ApplicationProjectCreatedPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationProjectCreatedPayload {
    pub project_id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub repository_identity: Option<Option<RepositoryIdentity>>,
    #[serde(deserialize_with = "de::required")]
    pub default_model_selection: Option<ModelSelection>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<Option<ThreadEnvMode>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub favicon_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_icon: Option<Option<ProjectIconOverride>>,
    pub scripts: Vec<ProjectScript>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_tracked_folder"
    )]
    pub tracked_folders: Option<Vec<ProjectTrackedFolder>>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationProjectDeletedEvent {
    #[serde(deserialize_with = "de_u64")]
    pub sequence: u64,
    pub event_id: EventId,
    pub aggregate_kind: lit::Project,
    pub aggregate_id: ProjectId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub command_id: Option<CommandId>,
    #[serde(deserialize_with = "de::required")]
    pub causation_event_id: Option<EventId>,
    #[serde(deserialize_with = "de::required")]
    pub correlation_id: Option<CommandId>,
    pub metadata: ApplicationEventMetadata,
    pub r#type: lit::ProjectDeleted,
    pub payload: ApplicationProjectDeletedPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationProjectDeletedPayload {
    pub project_id: ProjectId,
    pub deleted_at: String,
}

tagged_union! {
pub enum ApplicationProjectEvent: "type" {
ProjectCreated(Box<ApplicationProjectCreatedEvent>) = Some("project.created"),
ProjectMetaUpdated(Box<ApplicationProjectMetaUpdatedEvent>) = Some("project.meta-updated"),
ProjectDeleted(Box<ApplicationProjectDeletedEvent>) = Some("project.deleted"),
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationProjectMetaUpdatedEvent {
    #[serde(deserialize_with = "de_u64")]
    pub sequence: u64,
    pub event_id: EventId,
    pub aggregate_kind: lit::Project,
    pub aggregate_id: ProjectId,
    pub occurred_at: String,
    #[serde(deserialize_with = "de::required")]
    pub command_id: Option<CommandId>,
    #[serde(deserialize_with = "de::required")]
    pub causation_event_id: Option<EventId>,
    #[serde(deserialize_with = "de::required")]
    pub correlation_id: Option<CommandId>,
    pub metadata: ApplicationEventMetadata,
    pub r#type: lit::ProjectMetaUpdated,
    pub payload: ApplicationProjectMetaUpdatedPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationProjectMetaUpdatedPayload {
    pub project_id: ProjectId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_string"
    )]
    pub workspace_root: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub repository_identity: Option<Option<RepositoryIdentity>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_model_selection: Option<Option<ModelSelection>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub default_thread_env_mode: Option<Option<ThreadEnvMode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_pull: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_option_string"
    )]
    pub favicon_path: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub project_icon: Option<Option<ProjectIconOverride>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scripts: Option<Vec<ProjectScript>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_option_vec_project_tracked_folder"
    )]
    pub tracked_folders: Option<Vec<ProjectTrackedFolder>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub pinned_at: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de::some"
    )]
    pub archived_at: Option<Option<String>>,
    pub updated_at: String,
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

fn check_u64(v: &mut u64) -> check::Checked {
    check::int(*v, &[Rule::SafeInt, Rule::Ge(0.0)])?;
    Ok(())
}

fn de_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let mut value = <u64>::deserialize(d)?;
    check_u64(&mut value).map_err(D::Error::custom)?;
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

fn check_option_option_string(v: &mut Option<Option<String>>) -> check::Checked {
    if let Some(x0) = v.as_mut()
        && let Some(x1) = x0.as_mut()
    {
        check::text(x1, &[Rule::NonBlank])?;
    }
    Ok(())
}

fn de_option_option_string<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    let mut value = de::some(d)?;
    check_option_option_string(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}

fn check_option_vec_project_tracked_folder(
    v: &mut Option<Vec<ProjectTrackedFolder>>,
) -> check::Checked {
    if let Some(x0) = v.as_mut() {
        check::max_items(x0.len(), 128)?;
    }
    Ok(())
}

fn de_option_vec_project_tracked_folder<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<ProjectTrackedFolder>>, D::Error> {
    let mut value = <Option<Vec<ProjectTrackedFolder>>>::deserialize(d)?;
    check_option_vec_project_tracked_folder(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
