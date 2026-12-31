//! What the message composer knows and does, without a screen.
//!
//! The parts under it read the client's snapshots into plain values, or start work on the
//! client's thread and give a [`Reply`]. Nothing here keeps state of a chat: what the user has not
//! sent yet belongs to the screen's side.

mod actions;
mod answers;
mod context;
mod files;
mod folder;
mod goal;
mod history;
mod kept;
mod links;
mod machines;
mod models;
mod next;
mod notices;
mod picture;
mod queue;
mod records;
mod requests;
pub mod rich_text;
mod secrets;
mod send;
mod stash;
mod suggest;
mod turn;
mod upload;
mod visible_text;
mod wire;
mod words;

#[cfg(test)]
mod tests;

pub use actions::{
    GoalStep, HandoffOptions, act, answer_handoff, change_goal, context_parts, dismiss, find_files,
    handoff_options, mode_limits, set_favorite, skill_text,
};
pub use answers::AnswerBook;
pub use context::{
    CompactionOffer, ContextPart, ContextUse, compaction_offer, context_use, tells_context_parts,
};
pub use files::{
    CapturedWindow, FileKind, FileText, Intake, MAX_ATTACHMENTS, MAX_PICTURES, NewFile, Prepared,
    Preparing, SavedInput, ServerPlace, discard, file_text, prepare, save_inputs,
};
pub(crate) use folder::{Folders, keep as keep_folders};
pub use folder::{ShownFolder, folder_read_at};
pub(crate) use goal::token_text;
pub use goal::{Goal, goal};
pub use history::written_before;
pub use kept::{
    Destination, Kept, PendingSend, SendIntent, SendTiming, Unsent, read_kept, write_kept,
};
pub(crate) use links::without_context_links;
pub use machines::{Machine, Placement, least_busy, machines};
pub use models::{
    Driver, Model, ModelOption, OptionChoice, OptionKind, OptionRole, OptionValue,
    ProviderInstance, Selection, UsageWindow, allowed_interaction_mode, allowed_runtime_mode,
    can_switch_to, default_runtime_mode, default_selection, favorites, providers,
    wire as wire_selection,
};
pub(crate) use models::{
    REASONING_IDS, continues, find_model, last_begun, provider, provider_label, workspace,
};
pub use next::NextChats;
pub use notices::{Action, Detail, Notice, Tone, blocked, notices};
pub use queue::{QueuedMessage, Written, queue, waiting};
pub use records::{
    DraftContext, LinkedThread, draft_of, linked_threads, message_text, thread_link, title_seed,
};
pub use requests::{
    AgentRequest, Approval, ApprovalOption, Ask, HandoffAccount, HandoffPlace, HandoffPreview,
    HandoffProject, HandoffReview, ProposedPlan, Question, QuestionChoice, QuestionSet, SecretAsk,
    SecretField, asking_children, child_requests, handoff_places, is_request, requests,
    scheduled_move, scheduled_places,
};
pub use secrets::{PastedKey, pasted_keys};
pub use send::{
    Outgoing, OutgoingTarget, QueuedEdit, RequestAnswer, Sending, answer_request, answer_secret,
    edit_queued, fork, implement_plan, implement_plan_in_new_chat, keep_secret, resume,
    secure_text, send, send_queued, set_selection, start_side_chat, waits_for,
};
pub use stash::{Stashed, TakenBack, put_aside, read_stash, remove_stashed, take_back};
pub use suggest::{
    AppAction, MAX_FILES, Marker, Place, Suggestion, SuggestionKind, skill_file, suggest,
    suggest_files, suggest_models, suggest_projects, suggest_threads,
};
pub use turn::{StopPress, Turn, TurnPhase, is_last_answer, turn};
pub(crate) use turn::{active_run, session};
pub use upload::{Upload, remove_upload, upload};
pub use visible_text::{TextMark, VisibleText};
pub use wire::Reply;
pub use words::error_text;
