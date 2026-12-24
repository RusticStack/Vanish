//! The server as a part of its computer: started with it, and again after a crash. Not in the
//! TypeScript contracts.

use serde::Serialize;

use crate::{Read, lit};

string_enum! {
    pub enum BackgroundServiceState {
        // This computer cannot do it.
        Unavailable = "unavailable",
        Off = "off",
        On = "on",
        // Chosen, but it does not work as it should.
        Broken = "broken",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundService {
    pub state: BackgroundServiceState,
    /// For the user: why it is unavailable, or what is broken and helps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundServiceChange {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundServiceError {
    #[serde(rename = "_tag")]
    pub tag: lit::BackgroundServiceError,
    /// For the user, such as the command an administrator has to run once.
    pub message: String,
}
