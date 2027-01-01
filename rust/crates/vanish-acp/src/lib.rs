//! The Agent Client Protocol client for Antigravity, Devin and Grok Build.
//!
//! [`Agent`] is the program with an open session; the caller runs the turns. [`Login`] runs
//! `agy`'s own sign-in. Nothing here reads a vendor's files or calls a vendor's servers.

mod agent;
mod antigravity;
mod ask;
mod attachments;
mod cli;
mod elicitation;
mod error;
mod files;
mod gate;
mod grok;
mod login;
#[cfg(test)]
mod parity;
mod policy;
mod process;
mod rpc;
mod session;
mod terminal;
mod text;
mod tool;

pub use agent::Agent;
pub use antigravity::{
    ApiKey, Home, MINIMUM_VERSION, OwnMcpTools, Profile, SignIn, StepStatus, Steps, TodoStep,
    UpdateSteps, answered_option, approval_options, configured_mcp_servers, is_housekeeping,
    launch, option_of_kind, parse_version, permission_disposition, question, session_modes,
};
pub use ask::{ApprovalOption, Decision, Question, QuestionOption};
pub use attachments::{Attachment, AttachmentKind, prompt_blocks};
pub use cli::{CLI_DEFAULT, Cli};
pub use elicitation::{Answers, Form};
pub use error::Error;
pub use files::read_text_file;
pub use grok::{GrokQuestions, grok_completion};
pub use login::{Login, logout};
pub use policy::{ChangedPaths, Disposition, RuntimeMode, RuntimePolicy};
pub use process::Launch;
pub use rpc::{Incoming, RpcError};
pub use session::{ClientInfo, Model, SessionInfo, SessionOptions, select_values};
pub use terminal::{Terminal, TerminalCommand};
pub use text::{display_text, ends_inside_code};
pub use tool::{
    Progress, ToolState, bounded, first_text, is_forwarded_child_call, output_text, unified,
};
