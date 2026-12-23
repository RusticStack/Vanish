//! Client for `codex app-server`, the official program's interface for rich clients.
//!
//! Codex alone signs in, keeps tokens and talks to OpenAI; this crate only speaks to the
//! local process. Start with [`Codex::spawn`].

mod approval;
mod chatgpt;
mod client;
#[cfg(windows)]
mod dpapi;
mod elicitation;
mod error;
mod event;
mod home;
mod items;
mod launch;
mod models;
#[cfg(test)]
mod parity;
mod patch;
mod permissions;
pub mod protocol;
mod rpc;
mod session;
mod skill;
mod stderr;
mod usage;
mod vault;

pub use chatgpt::{ChatGptAccount, ChatGptSignIn, SignInAttempt, SignInError, use_chatgpt_plan};
pub use client::{
    Codex, Config, Events, Input, Login, LoginFlow, Mode, Thread, ThreadOptions, Trigger,
    TurnOptions,
};
pub use error::{Error, METHOD_NOT_FOUND};
pub use event::{
    ApprovalKind, ApprovalOption, ApprovalRequest, Decision, Event, EventKind, Failure,
    FailureClass, FileChange, FileOperation, McpTool, NoticeLevel, Question, QuestionOption,
    QuestionRequest, StepStatus, TodoStep, TokenUsage, Tool, ToolCall, ToolStatus, TurnStatus,
    UsageWindow, UsageWindowKind,
};
pub use home::{HomeError, HomeLayout};
pub use launch::{Launch, tokenize};
pub use models::{Capabilities, Choice, Model, OptionDescriptor};
pub use permissions::{Access, Permissions};
pub use usage::{AccountUsage, ResetCredits};
