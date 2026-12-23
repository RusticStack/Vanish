//! Subscriptions for clients (`ThreadStream.ts`, `ShellStream.ts`, `CommandOutputHub.ts`):
//! committed events become `vanish_rpc` stream items. Package B.
// Signatures from package 0. Package B implements them and removes this line.
#![allow(unused_variables, dead_code)]

pub mod attention;

use vanish_contracts::{RunId, ThreadId, TurnItemId};
// The subscribe methods are a `vanish_rpc::Service`.
use vanish_rpc as _;

use crate::Env;

/// What a provider shows while it works and is never stored: command output and prompt
/// suggestions. [`crate::sessions`] writes, subscribers read.
#[derive(Debug, Default)]
pub struct Live {}

impl Live {
    pub fn command_output(
        &self,
        thread_id: &ThreadId,
        item_id: &TurnItemId,
        chunk: &str,
        replace: bool,
    ) {
        todo!("package B")
    }

    /// Empty `text` withdraws it.
    pub fn prompt_suggestion(&self, thread_id: &ThreadId, run_id: &RunId, text: &str) {
        todo!("package B")
    }
}

/// The core's side of the subscribe methods; package B implements `vanish_rpc::Service`
/// for it.
pub struct CoreStreams {
    env: Env,
    live: std::sync::Arc<Live>,
}

impl CoreStreams {
    #[must_use]
    pub fn new(env: Env, live: std::sync::Arc<Live>) -> Self {
        Self { env, live }
    }
}
