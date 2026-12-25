//! The parts of codex-cli 0.179.0's messages that this client reads.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum Account {
    #[serde(rename = "apiKey")]
    ApiKey,
    #[serde(rename = "chatgpt")]
    Chatgpt {
        email: Option<String>,
        #[serde(rename = "planType")]
        plan_type: String,
    },
    #[serde(rename = "amazonBedrock")]
    AmazonBedrock,
    #[serde(rename = "gcp")]
    Gcp,
    /// A variant added after the pinned CLI.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AccountLoginCompletedNotification {
    pub error: Option<String>,
    #[serde(rename = "loginId")]
    pub login_id: Option<String>,
    pub success: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApplyPatchApprovalParams {
    #[serde(rename = "callId")]
    pub call_id: String,
    #[serde(rename = "conversationId")]
    pub conversation_id: String,
    #[serde(rename = "fileChanges")]
    pub file_changes: BTreeMap<String, FileChange>,
    #[serde(rename = "grantRoot")]
    pub grant_root: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CommandExecutionRequestApprovalParams {
    #[serde(rename = "approvalId")]
    pub approval_id: Option<String>,
    pub command: Option<String>,
    pub cwd: Option<String>,
    #[serde(rename = "itemId")]
    pub item_id: String,
    #[serde(rename = "networkApprovalContext")]
    pub network_approval_context: Option<NetworkApprovalContext>,
    #[serde(rename = "proposedNetworkPolicyAmendments")]
    pub proposed_network_policy_amendments: Option<Vec<Value>>,
    pub reason: Option<String>,
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "turnId")]
    pub turn_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConsumeAccountRateLimitResetCreditResponse {
    pub outcome: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExecCommandApprovalParams {
    #[serde(rename = "approvalId")]
    pub approval_id: Option<String>,
    #[serde(rename = "callId")]
    pub call_id: String,
    pub command: Vec<String>,
    #[serde(rename = "conversationId")]
    pub conversation_id: String,
    pub cwd: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum FileChange {
    #[serde(rename = "add")]
    Add,
    #[serde(rename = "delete")]
    Delete,
    #[serde(rename = "update")]
    Update { move_path: Option<String> },
    /// A variant added after the pinned CLI.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FileChangeRequestApprovalParams {
    #[serde(rename = "grantRoot")]
    pub grant_root: Option<String>,
    #[serde(rename = "itemId")]
    pub item_id: String,
    pub reason: Option<String>,
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "turnId")]
    pub turn_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FileUpdateChange {
    pub kind: PatchChangeKind,
    pub path: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GetAccountResponse {
    pub account: Option<Account>,
    #[serde(rename = "requiresOpenaiAuth")]
    pub requires_openai_auth: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemCompletedNotification {
    pub item: ThreadItem,
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "turnId")]
    pub turn_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemStartedNotification {
    pub item: ThreadItem,
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "turnId")]
    pub turn_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum LoginAccountResponse {
    #[serde(rename = "apiKey")]
    ApiKey,
    #[serde(rename = "chatgpt")]
    Chatgpt {
        #[serde(rename = "authUrl")]
        auth_url: String,
        #[serde(rename = "loginId")]
        login_id: String,
    },
    #[serde(rename = "chatgptDeviceCode")]
    ChatgptDeviceCode {
        #[serde(rename = "loginId")]
        login_id: String,
        #[serde(rename = "userCode")]
        user_code: String,
        #[serde(rename = "verificationUrl")]
        verification_url: String,
    },
    /// A sign-in this client does not start.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Model {
    #[serde(rename = "additionalSpeedTiers", default)]
    pub additional_speed_tiers: Vec<String>,
    #[serde(rename = "availableAccessPrograms")]
    pub available_access_programs: Option<ModelAccessPrograms>,
    #[serde(rename = "defaultReasoningEffort")]
    pub default_reasoning_effort: String,
    #[serde(rename = "defaultServiceTier")]
    pub default_service_tier: Option<String>,
    #[serde(rename = "displayName")]
    pub display_name: String,
    #[serde(rename = "inputModalities", default)]
    pub input_modalities: Vec<String>,
    #[serde(rename = "isDefault")]
    pub is_default: bool,
    pub model: String,
    #[serde(rename = "serviceTiers", default)]
    pub service_tiers: Vec<ModelServiceTier>,
    #[serde(rename = "supportedReasoningEfforts")]
    pub supported_reasoning_efforts: Vec<ReasoningEffortOption>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelAccessPrograms {
    pub cyber: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelListResponse {
    pub data: Vec<Model>,
    #[serde(rename = "nextCursor")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelServiceTier {
    pub description: String,
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NetworkApprovalContext {
    pub host: String,
    pub protocol: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum PatchChangeKind {
    #[serde(rename = "add")]
    Add,
    #[serde(rename = "delete")]
    Delete,
    #[serde(rename = "update")]
    Update { move_path: Option<String> },
    /// A variant added after the pinned CLI.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PermissionsRequestApprovalParams {
    #[serde(rename = "itemId")]
    pub item_id: String,
    pub reason: Option<String>,
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "turnId")]
    pub turn_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReasoningEffortOption {
    #[serde(rename = "reasoningEffort")]
    pub reasoning_effort: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SkillInterface {
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
    #[serde(rename = "shortDescription")]
    pub short_description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SkillMetadata {
    pub description: String,
    pub enabled: bool,
    pub interface: Option<SkillInterface>,
    pub name: String,
    pub path: String,
    pub scope: String,
    #[serde(rename = "shortDescription")]
    pub short_description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SkillsListEntry {
    pub cwd: String,
    pub skills: Vec<SkillMetadata>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SkillsListResponse {
    pub data: Vec<SkillsListEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadClosedNotification {
    #[serde(rename = "threadId")]
    pub thread_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum ThreadItem {
    #[serde(rename = "fileChange")]
    FileChange {
        changes: Vec<FileUpdateChange>,
        id: String,
    },
    #[serde(rename = "collabAgentToolCall")]
    CollabAgentToolCall {
        #[serde(rename = "receiverThreadIds")]
        receiver_thread_ids: Vec<String>,
    },
    #[serde(rename = "subAgentActivity")]
    SubAgentActivity {
        #[serde(rename = "agentThreadId")]
        agent_thread_id: String,
    },
    /// An item no approval depends on.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadListTurn {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ThreadTurnsListResponse {
    pub data: Vec<ThreadListTurn>,
    #[serde(rename = "nextCursor")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ToolRequestUserInputOption {
    pub description: String,
    pub label: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ToolRequestUserInputParams {
    #[serde(rename = "itemId")]
    pub item_id: String,
    pub questions: Vec<ToolRequestUserInputQuestion>,
    #[serde(rename = "threadId")]
    pub thread_id: String,
    #[serde(rename = "turnId")]
    pub turn_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ToolRequestUserInputQuestion {
    pub header: String,
    pub id: String,
    pub options: Option<Vec<ToolRequestUserInputOption>>,
    pub question: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Turn {
    pub id: String,
    pub status: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TurnCompletedNotification {
    #[serde(rename = "threadId")]
    pub thread_id: String,
    pub turn: Turn,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TurnStartedNotification {
    #[serde(rename = "threadId")]
    pub thread_id: String,
    pub turn: Turn,
}
