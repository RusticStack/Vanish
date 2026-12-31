//! What the app of a computer does for the server next to it, which has no way of its own to
//! servers that are reached over SSH.

use serde::Serialize;

use crate::{
    EnvironmentId, ProviderDriverKind, ProviderInstanceId, ProviderInteractionMode, Read,
    RuntimeMode, ThreadHandoffOptionsOutputOptionsItemProjectChoicesItem, ThreadId, lit,
};

/// A server the app holds a way to. It counts for as long as the stream is open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct PeersOfferInput {
    pub environment_id: EnvironmentId,
    /// Where the app's way begins, on 127.0.0.1.
    pub port: u16,
}

/// What another server says needs its user, for the devices that do not reach it themselves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct PeersPassOnInput {
    pub environment_id: EnvironmentId,
    pub label: String,
    /// `items` starts with every request that is open there: what was said before about any other
    /// one is withdrawn.
    pub is_whole: bool,
    pub items: Vec<PassedAttention>,
}

/// An item of `orchestration.subscribeAttention` of that server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct PassedAttention {
    pub sequence: u64,
    pub thread_id: ThreadId,
    pub title: String,
    /// `finished`, `failed`, `limited`, `approval`, `question` or `cleared`.
    pub attention: String,
    pub text: String,
    /// On `cleared`: the sequence of the item it withdraws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clears: Option<u64>,
}

/// It was not kept, so the app must pass it on again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct PeersPassOnError {
    #[serde(rename = "_tag")]
    pub tag: lit::PeersPassOnError,
    pub message: String,
}

/// One destination as shown in the move confirmation. An instance id belongs only to its
/// environment. The public sign-in and the project must still match when the chat arrives.
#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandoffTarget {
    pub environment_id: EnvironmentId,
    pub driver: ProviderDriverKind,
    pub instance_id: ProviderInstanceId,
    pub label: String,
    /// Derived only from the public account information reported by the program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    pub model: String,
    pub model_available: bool,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ThreadHandoffOptionsOutputOptionsItemProjectChoicesItem>,
    /// Absent when the project inherits the account's setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What was chosen on the source, paired with the folder that actually landed.
#[derive(Debug, Clone, PartialEq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationV2ImportDestination {
    pub target: ThreadHandoffTarget,
    pub worktree_path: String,
}
