//! Types of `packages/contracts/src/baseSchemas.ts`.

#[allow(unused_imports)]
use crate::*;
use crate::check::{Rule};

string_enum! {
pub enum ClientConnectionMethod {
Direct = "direct",
Ssh = "ssh",
Relay = "relay",
Unknown = "unknown",
}
}

string_enum! {
pub enum ClientDeviceType {
Desktop = "desktop",
Phone = "phone",
Tablet = "tablet",
Unknown = "unknown",
}
}

string_enum! {
pub enum ClientOs {
MacOs = "macOS",
Windows = "Windows",
Linux = "Linux",
Ios = "iOS",
Android = "Android",
ChromeOs = "ChromeOS",
Other = "other",
Unknown = "unknown",
}
}

string_enum! {
pub enum ClientSurface {
Web = "web",
Desktop = "desktop",
Mobile = "mobile",
Cli = "cli",
}
}

string_enum! {
pub enum ClientWebDeployment {
Hosted = "hosted",
Server = "server",
}
}

string_enum! {
pub enum DpopFailureReason {
TimeWindow = "time_window",
KeyMismatch = "key_mismatch",
RequestMismatch = "request_mismatch",
TokenMismatch = "token_mismatch",
Replay = "replay",
InvalidProof = "invalid_proof",
}
}

text_newtype!(ApprovalRequestId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(AuthSessionId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(CheckpointId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(CheckpointRef, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(CheckpointScopeId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(CommandId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ContextHandoffId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ContextTransferId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(EnvironmentId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(EventId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(HomeWidgetId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(MessageId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(NodeId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(PlanId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProjectId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProviderItemId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProviderSessionId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProviderThreadId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProviderTurnId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(RawEventId, &[Rule::Trim, Rule::NonBlank]);

int_newtype!(RpcClientId, &[Rule::SafeInt, Rule::Ge(0.0)]);

text_newtype!(RunAttemptId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(RunId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(RuntimeRequestId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ScheduledTaskId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(SecretRef, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ThreadId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(TurnId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(TurnItemId, &[Rule::Trim, Rule::NonBlank]);

pub type CliArgsString = String;

pub type GitRefName = String;

pub type IsoDateTime = String;

pub type NonBlankString = String;

pub type NonNegativeInt = u64;

pub type PortSchema = u64;

pub type PositiveInt = u64;

pub type TrimmedNonEmptyString = String;

pub type TrimmedString = String;

