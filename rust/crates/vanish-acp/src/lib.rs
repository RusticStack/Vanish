//! The Agent Client Protocol client that drives Google's own `agy acp`.
//!
//! [`Agent`] is the program with an open session, for a caller that runs the turns.
//! [`Session::start`] starts the program, opens a session and returns a handle plus a bounded
//! stream of provider-neutral [`event::Event`]s. [`Login`] runs `agy`'s own sign-in. Nothing
//! here reads a vendor's files or calls a vendor's servers.

mod agent;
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

pub use agent::Agent;
pub use antigravity::{
    ApiKey, Home, MINIMUM_VERSION, OwnMcpTools, Profile, SignIn, Steps, UpdateSteps,
    answered_option, approval_options, launch, option_of_kind, parse_version,
    permission_disposition, question, session_mode,
};
pub use attachments::{Attachment, AttachmentKind, prompt_blocks};
pub use elicitation::{Answers, Form};
pub use error::Error;
pub use event::{Decision, Question, StepStatus, TodoStep};
pub use files::read_text_file;
pub use login::{Login, logout};
pub use policy::{ApprovalPolicy, ChangedPaths, Disposition, RuntimeMode, RuntimePolicy, Sandbox};
pub use process::Launch;
pub use rpc::{Incoming, RpcError};
pub use session::{
    ClientInfo, Model, Session, SessionInfo, SessionOptions, Timeouts, select_values,
};
pub use tool::{
    Progress, ToolState, bounded, first_text, is_forwarded_child_call, output_text, unified,
};
pub use transcript::{display_text, ends_inside_code};
