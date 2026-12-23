//! Everything the server does with GitHub, through the user's own `gh` program and login.
//! This crate never reads or stores a GitHub token.

pub mod api;
mod cache;
pub mod documents;
pub mod error;
mod flight;
pub mod gh;
pub mod issue;
pub mod limits;
pub mod model;
pub mod pr;
mod process;
pub mod source;
pub mod time;
pub(crate) mod value;
pub mod watch;

pub use api::{GitHub, interactive};
pub use error::{Error, Result};
pub use gh::GhProgram;
