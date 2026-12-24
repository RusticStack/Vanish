//! What Vanish does with GitHub that an agent's own `gh` cannot: watching pull requests, the state
//! of a chat's pull request, the pull request of a branch, cloning, and checking a pull request out
//! into a worktree. Every request goes through the user's `gh`; this crate never asks for or holds
//! a token.

pub mod api;
pub mod branches;
pub mod checkout;
mod checks;
pub mod clone;
mod error;
mod gh;
mod limits;
pub mod model;
pub mod pull;
pub mod release;
pub mod repo;
pub mod source;
mod time;
mod value;
pub mod watch;

pub use api::{GitHub, interactive};
pub use error::{Error, Result};
pub use gh::GhProgram;
