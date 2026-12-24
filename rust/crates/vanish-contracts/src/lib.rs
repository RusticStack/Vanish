//! The wire contracts between Vanish clients and servers, as serde types.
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
mod background_service;
pub mod json;
mod messages;
mod orca;
mod peers;
mod quit;
mod read;
mod rpc;
mod server_config;
mod sparse;
pub mod types;
mod wire;

/// Whether the server config carries `auth`. Cargo switches a feature on for a whole build, so a
/// server asks here and not its own features: a client built with it refuses a config without.
pub const LEGACY_CLIENT: bool = cfg!(feature = "legacy-client");

pub(crate) use vanish_contracts_derive::Read;

pub use digest::canonical_json_digest;
pub use generated::*;
pub use hand::*;
pub use orca::*;
pub use peers::*;
pub use quit::*;
pub use background_service::*;
pub use rpc::{Rpc, RpcKind};
pub use sparse::server_settings_defaults_digest;
pub use types::{DateTimeUtc, DurationMillis, EffectOption, Empty, JsonText, Never, Redacted};
pub use wire::shell::{compact_shell_project_row, compact_shell_thread_row};
