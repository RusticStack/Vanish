//! An opened chat: its records, and how the server's stream changes them.

pub(crate) mod apply;
mod cited;
mod copied;
mod data;
pub(crate) mod history;
mod items;
mod mentions;
mod names;
mod reported;
mod shown;
pub(crate) mod visibility;

pub use cited::{Passage, quote_link};
pub use copied::Copied;
pub use data::{
    ChatData, Checkpoint, CheckpointScope, ContextHandoff, ContextTransfer, ExecutionNode, Message,
    Plan, ProviderSession, ProviderThread, ProviderTurn, Records, Row, Run, RunAttempt,
    RuntimeRequest, Streamed, Subagent, Thread,
};
pub use items::{TurnItem, TurnItemExt};
pub use mentions::{Mentions, NamedModel, NamedSkill};
pub use names::{
    HandoffSide, effort_name, handoff_sides, model_name, pending_handoff, switch_label,
};
pub use reported::{Reported, reported};
pub use shown::{Chip, Selected, Shown};
