//! Pull requests, repositories and worktrees through the user's own `gh` and `gt`.
//! Only those programs sign in. The server never asks for or holds their tokens.

pub mod api;
pub mod branches;
pub mod checkout;
mod checks;
pub mod clone;
mod error;
mod gh;
mod gitea;
mod limits;
pub mod model;
mod providers;
pub mod pull;
pub mod repo;
pub mod source;
mod time;
mod value;
pub mod watch;

pub use api::{GitHub, interactive};
pub use error::{Error, Result};
pub use gh::GhProgram;
pub use gitea::{Gitea, GiteaAccount, GiteaDiscovery, GiteaHosts};
pub use providers::{Providers, Reading};
