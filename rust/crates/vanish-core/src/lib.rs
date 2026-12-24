//! The core: commands, events, stored state and effects. The README says how each part behaves.
//!
//! [`model`] holds the types the other modules share.
//!
//! | What | Modules |
//! |---|---|
//! | Storage | [`store`], [`ids`] |
//! | Reading and streaming | [`read`], [`streams`] |
//! | Decisions on one thread | [`decide`] (`view`, `plan`, `policy`, `messages`, `queue`, `runs`, `requests`, `stop`, `metadata`), [`dispatch`] |
//! | Decisions across threads, reactions, recovery | [`decide`] (`delegation`, `fork`, `handoff`, `provider_switch`, `settlement`), [`react`], [`recovery`] |
//! | Effects | [`effects`] |
//! | Providers | [`sessions`] |
//! | Chats for agents, workflows and the server | [`threads`] |
//! | Pull requests of chats, settling | [`pulls`], [`settling`] |

pub mod decide;
pub mod dispatch;
pub mod effects;
pub mod ids;
pub mod model;
mod nap;
pub mod output_schema;
pub mod pulls;
pub mod react;
pub mod read;
pub mod recovery;
pub mod sessions;
pub mod settling;
pub mod store;
pub mod streams;
pub mod supervise;
#[cfg(feature = "testing")]
pub mod testing;
pub mod threads;

use std::sync::Arc;

/// What every module that does work is given.
#[derive(Clone)]
pub struct Env {
    pub store: store::Store,
    pub clock: Arc<dyn model::Clock>,
    pub ids: Arc<dyn model::IdSource>,
    pub settings: Arc<dyn model::SettingsSource>,
}
