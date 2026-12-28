//! A server replaces itself with a newer version.

use serde::Serialize;

use crate::{Read, lit};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ServerUpdate {
    /// That of the app that asks, which has to be newer than the server's.
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Read)]
#[serde(rename_all = "camelCase")]
pub struct ServerUpdateError {
    #[serde(rename = "_tag")]
    pub tag: lit::ServerUpdateError,
    /// For the user: why the old version stays.
    pub message: String,
}
