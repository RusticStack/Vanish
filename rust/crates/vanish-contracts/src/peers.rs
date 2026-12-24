//! What the app of a computer does for the server next to it, which has no way of its own to
//! servers that are reached over SSH. Not in the TypeScript contracts.

use serde::Serialize;

use crate::{EnvironmentId, Read, ThreadId, lit};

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
