//! Types of `packages/contracts/src/orchestrationProject.ts`.

use crate::check::{self, Rule};
use crate::de;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationProjectShell {
    pub id: ProjectId,
    #[serde(deserialize_with = "de_string")]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_custom_title: Option<bool>,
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
    pub project_icon: Option<Option<ReceivedProjectIcon>>,
    pub scripts: Vec<ProjectScript>,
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
    pub created_at: String,
    pub updated_at: String,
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
