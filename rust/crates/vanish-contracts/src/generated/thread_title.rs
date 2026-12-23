//! Types of `packages/contracts/src/threadTitle.ts`.

#[allow(unused_imports)]
use crate::*;
use serde::{Deserialize, Serialize};

string_enum! {
pub enum ThreadTitleRegenerationStatus {
Renamed = "renamed",
Unchanged = "unchanged",
Failed = "failed",
}
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadTitleRegenerationOutcome {
    pub status: ThreadTitleRegenerationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadTitleRegeneration {
    pub request_id: CommandId,
    pub started_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastThreadTitleRegeneration {
    pub status: ThreadTitleRegenerationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub request_id: CommandId,
    pub completed_at: String,
}
