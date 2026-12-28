//! The wire contracts between Vanish clients and servers, as serde types.
//!
//! Deserializing applies the wire's trimming, defaults, limits and forward compatibility rules.

#[macro_use]
mod macros;

mod background;
mod background_service;
pub mod check;
mod custom;
pub mod de;
mod device;
mod digest;
mod generated;
mod hand;
mod homes;
pub mod json;
mod messages;
mod orca;
mod peers;
pub mod pull;
mod quit;
mod read;
mod rpc;
mod server_update;
mod snooze;
pub mod types;
mod wire;

pub(crate) use vanish_contracts_derive::Read;

pub use background::BackgroundRules;
pub use background_service::*;
pub use device::*;
pub use digest::canonical_json_digest;
pub use generated::*;
pub use hand::*;
pub use homes::*;
pub use orca::*;
pub use peers::*;
pub use quit::*;
pub use rpc::{Rpc, RpcKind};
pub use server_update::*;
pub use snooze::*;
pub use types::{DateTimeUtc, DurationMillis, EffectOption, Empty, JsonText, Never, Redacted};
pub use wire::shell::{compact_shell_project_row, compact_shell_thread_row};
