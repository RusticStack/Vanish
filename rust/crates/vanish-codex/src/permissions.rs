//! What a turn may do without asking.

use serde_json::{Map, Value, json};

/// The access the user chose for a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    ApprovalRequired,
    AutoAcceptEdits,
    /// Codex's own reviewer decides.
    Auto,
    FullAccess,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Permissions {
    pub access: Access,
    /// More directories a `workspaceWrite` sandbox may write.
    pub extra_roots: Vec<String>,
    read_only: bool,
}

impl Permissions {
    pub fn new(access: Access) -> Self {
        Self {
            access,
            extra_roots: Vec::new(),
            read_only: false,
        }
    }

    /// For a computer whose organization allows no sandbox but the read-only one: Codex refuses
    /// a turn with another.
    pub fn keep_read_only(&mut self) {
        self.read_only = self.access == Access::ApprovalRequired;
    }

    /// Full access still has Codex ask before commands it deems dangerous; those are
    /// approved for the user.
    pub(crate) fn approves_commands(&self) -> bool {
        self.access == Access::FullAccess
    }

    fn approval(&self) -> Value {
        match self.access {
            Access::ApprovalRequired => "untrusted".into(),
            Access::AutoAcceptEdits | Access::Auto => "on-request".into(),
            // `never` also rejects browser and app access prompts before the client sees them.
            Access::FullAccess => json!({ "granular": {
                "mcp_elicitations": true,
                "request_permissions": false,
                "rules": false,
                "sandbox_approval": false,
                "skill_approval": false,
            }}),
        }
    }

    fn reviewer(&self) -> &'static str {
        match self.access {
            Access::Auto => "auto_review",
            _ => "user",
        }
    }

    fn sandbox(&self) -> Value {
        if self.read_only {
            return json!({ "type": "readOnly" });
        }
        if self.access == Access::FullAccess {
            return json!({ "type": "dangerFullAccess" });
        }
        // Codex runs a command inside the sandbox even after the user allowed it. With
        // `readOnly` an allowed write fails: on Windows for good, because Codex does not
        // recognize PowerShell's "Access to the path is denied" as the sandbox's refusal, and
        // elsewhere it asks again and then drops the sandbox. What asks first is
        // `untrusted`, whatever the sandbox.
        let mut policy = json!({ "type": "workspaceWrite" });
        if !self.extra_roots.is_empty() {
            let mut roots: Vec<&String> = Vec::new();
            for root in &self.extra_roots {
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
            policy["writableRoots"] = json!(roots);
        }
        policy
    }

    /// Adds the fields `turn/start` takes.
    pub(crate) fn turn_params(&self, params: &mut Map<String, Value>) {
        params.insert("approvalPolicy".to_owned(), self.approval());
        params.insert("approvalsReviewer".to_owned(), self.reviewer().into());
        params.insert("sandboxPolicy".to_owned(), self.sandbox());
    }

    /// Adds the fields `thread/resume` and `thread/fork` take. Codex continues an active goal
    /// on load with the thread's last permissions, before the next turn can set them. A load
    /// takes a sandbox mode only, so any sandbox but full access loads read-only.
    pub(crate) fn load_params(&self, params: &mut Map<String, Value>) {
        params.insert("approvalsReviewer".to_owned(), self.reviewer().into());
        params.insert("approvalPolicy".to_owned(), self.approval());
        let sandbox = match self.access {
            Access::FullAccess => "danger-full-access",
            _ => "read-only",
        };
        params.insert("sandbox".to_owned(), sandbox.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(permissions: &Permissions) -> Value {
        let mut params = Map::new();
        permissions.turn_params(&mut params);
        params.into()
    }

    #[test]
    fn extra_roots_join_a_workspace_sandbox_once() {
        let mut permissions = Permissions::new(Access::Auto);
        permissions.extra_roots = ["/a", "/a", "/b"].map(str::to_owned).to_vec();
        let params = params(&permissions);
        assert_eq!(
            params["sandboxPolicy"]["writableRoots"],
            json!(["/a", "/b"])
        );
        assert_eq!(params["approvalsReviewer"], "auto_review");
    }

    #[test]
    fn ask_first_asks_for_everything_and_lets_an_allowed_command_write() {
        let mut permissions = Permissions::new(Access::ApprovalRequired);
        assert_eq!(
            params(&permissions),
            json!({
                "approvalPolicy": "untrusted",
                "approvalsReviewer": "user",
                "sandboxPolicy": { "type": "workspaceWrite" },
            })
        );
        permissions.keep_read_only();
        let kept = params(&permissions);
        assert_eq!(kept["approvalPolicy"], "untrusted");
        assert_eq!(kept["sandboxPolicy"], json!({ "type": "readOnly" }));
    }

    #[test]
    fn a_load_never_gets_more_than_the_turn() {
        let mut params = Map::new();
        Permissions::new(Access::AutoAcceptEdits).load_params(&mut params);
        assert_eq!(
            Value::from(params),
            json!({ "approvalsReviewer": "user", "approvalPolicy": "on-request", "sandbox": "read-only" })
        );
    }
}
