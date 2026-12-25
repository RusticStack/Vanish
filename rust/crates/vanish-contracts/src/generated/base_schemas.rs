use crate::check::Rule;
#[allow(unused_imports)]
use crate::*;

string_enum! {
pub enum ClientSurface {
Web = "web",
Desktop = "desktop",
Mobile = "mobile",
Cli = "cli",
}
}

text_newtype!(ApprovalRequestId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(CheckpointId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(CheckpointRef, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(CheckpointScopeId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(CommandId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ContextHandoffId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ContextTransferId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(EnvironmentId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(EventId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(MessageId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(NodeId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(PlanId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProjectId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProviderItemId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProviderSessionId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProviderThreadId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ProviderTurnId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(RawEventId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(RunAttemptId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(RunId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(RuntimeRequestId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ScheduledTaskId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(SecretRef, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(ThreadId, &[Rule::Trim, Rule::NonBlank]);

text_newtype!(TurnItemId, &[Rule::Trim, Rule::NonBlank]);
