//! The Agent Client Protocol client that drives Google's own `agy acp`.
//!
//! [`Session::start`] starts the program, opens a session and returns a handle plus a bounded
//! stream of provider-neutral [`event::Event`]s. [`Login`] runs `agy`'s own sign-in. Nothing
//! here reads a vendor's files or calls a vendor's servers.

mod antigravity;
mod attachments;
mod elicitation;
mod error;
pub mod event;
mod files;
mod login;
#[cfg(test)]
mod parity;
mod patch;
mod policy;
mod process;
mod rpc;
mod session;
mod tool;
mod transcript;

pub use antigravity::{ApiKey, OwnMcpTools, Profile, SignIn, launch, parse_version};
pub use attachments::{Attachment, AttachmentKind, prompt_blocks};
pub use elicitation::Answers;
pub use error::Error;
pub use login::{Login, logout};
pub use policy::{ApprovalPolicy, RuntimeMode, RuntimePolicy, Sandbox};
pub use process::Launch;
pub use session::{ClientInfo, Model, Session, SessionInfo, SessionOptions, Timeouts};
