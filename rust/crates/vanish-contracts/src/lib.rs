//! The wire contracts between Vanish clients and servers, as serde types.
//!
//! Deserializing applies the wire's trimming, defaults, limits and forward compatibility rules.

#[macro_use]
mod macros;

pub mod check;
mod custom;
pub mod de;
mod device;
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

pub(crate) use vanish_contracts_derive::Read;

pub use device::*;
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
