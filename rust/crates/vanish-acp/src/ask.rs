//! What the agent asks the user, and what the user can answer.

use serde::Serialize;

/// The user's answer to an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Accept,
    AcceptForSession,
    Decline,
    Cancel,
}

/// One button the user can press.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApprovalOption {
    pub decision: Decision,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// One question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
    /// `false` means only the listed options are valid answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_custom_answer: Option<bool>,
    /// Whether an answer must be given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    /// Fewest options a multi-select answer may hold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_selections: Option<u32>,
}

/// One choice of a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}
