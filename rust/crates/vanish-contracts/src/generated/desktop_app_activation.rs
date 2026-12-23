//! Types of `packages/contracts/src/desktopAppActivation.ts`.

use crate::check::{self, Rule};
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

string_enum! {
pub enum DesktopAppActivationErrorCode {
InvalidRequest = "invalid-request",
RendererUnavailable = "renderer-unavailable",
EnvironmentUnavailable = "environment-unavailable",
PlatformMismatch = "platform-mismatch",
ProjectCreateFailed = "project-create-failed",
ThreadOpenFailed = "thread-open-failed",
RequestTimeout = "request-timeout",
InternalError = "internal-error",
}
}

string_enum! {
pub enum DesktopAppActivationPlatform {
Darwin = "darwin",
Linux = "linux",
Win32 = "win32",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopAppActivationFailure {
    pub version: lit::N1,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
    pub ok: lit::False,
    pub code: DesktopAppActivationErrorCode,
    #[serde(deserialize_with = "de_string")]
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopAppActivationRequest {
    pub version: lit::N1,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
    pub r#type: lit::OpenWorkspace,
    #[serde(deserialize_with = "de_string")]
    pub workspace_root: String,
    pub platform: DesktopAppActivationPlatform,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DesktopAppActivationResponse {
    DesktopAppActivationSuccess(DesktopAppActivationSuccess),
    DesktopAppActivationFailure(DesktopAppActivationFailure),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopAppActivationSuccess {
    pub version: lit::N1,
    #[serde(deserialize_with = "de_string")]
    pub request_id: String,
    pub ok: lit::True,
    pub project_id: ProjectId,
    pub thread_id: ThreadId,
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
