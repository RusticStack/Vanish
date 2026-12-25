#[allow(unused_imports)]
use crate::*;

string_enum! {
pub enum AuthMcpClientAccess {
ReadOnly = "read-only",
ApprovalRequired = "approval-required",
AutoAcceptEdits = "auto-accept-edits",
Auto = "auto",
FullAccess = "full-access",
}
}
