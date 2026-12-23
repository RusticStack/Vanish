//! The wire contracts between T3 Code clients and servers, as serde types.
//!
//! The JSON is the JSON of `packages/contracts`. Deserializing applies the same
//! trimming, defaults, limits and forward compatibility rules.

#[macro_use]
mod macros;

pub mod check;
mod custom;
pub mod de;
mod digest;
mod generated;
mod hand;
pub mod json;
mod messages;
mod rpc;
mod server_config;
mod sparse;
pub mod types;
mod wire;

pub use digest::canonical_json_digest;
pub use generated::*;
pub use hand::*;
pub use rpc::{Rpc, RpcKind, contains_secret_reference, required_scopes};
pub use sparse::server_settings_defaults_digest;
pub use types::{DateTimeUtc, DurationMillis, EffectOption, Empty, JsonText, Never, Redacted};
