//! What ends when the app and its server end. Not in the TypeScript contracts.

use serde::Serialize;

use crate::{Read, lit};

/// Asked when the last window closes: what would stop with the server, in numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct QuitEffects {
    /// The server runs as a service of this computer and goes on without the app.
    pub service: bool,
    /// Chats with a run that goes or is queued.
    pub agents: u32,
    /// Scheduled tasks with a next time.
    pub schedules: u32,
    /// Workflow runs that have not ended.
    pub workflows: u32,
    /// Chats that go on by themselves later: after news of a pull request, the end of background
    /// work or a usage limit's reset.
    pub watches: u32,
    /// Clients connected besides the one that asks.
    pub devices: u32,
}

/// It could not be counted, so the app must not say that nothing stops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct QuitEffectsError {
    #[serde(rename = "_tag")]
    pub tag: lit::QuitEffectsError,
    pub message: String,
}
