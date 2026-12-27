//! Claude Code through Anthropic's unmodified Agent SDK, hosted in a small worker process that
//! drives the user's own `claude` program, with its messages turned into provider-neutral
//! events.
//!
//! Signing in, keeping tokens and talking to Anthropic are done by that program alone. This
//! crate never reads a login file and makes no network request.

pub mod account;
pub mod auth;
mod context;
pub mod event;
pub mod executable;
mod history;
mod host;
pub mod message;
mod modes;
mod options;
pub mod runtime;
mod session;
pub mod status;
mod tools;
mod transcripts;
mod translate;
pub mod workflow;

pub use account::Account;
pub use context::{ContextPart, ContextUsage};
pub use event::Event;
pub use history::{RESUME_PROMPT, resume_session_at};
pub use host::{Claude, HostError, WorkerConfig};
pub use modes::{ModeAvailability, SettingsSource, auto_unavailable_message};
pub use options::{PermissionMode, SessionOptions, SessionStart};
pub use session::{Control, Session, SessionError};
pub use translate::Decision;
