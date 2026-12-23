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

/// The permissions of a thread, with any explicit overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct Permissions {
    pub access: Access,
    /// Replaces the mode's approval policy; `null` leaves the choice to Codex.
    pub approval_policy: Option<Value>,
    /// Replaces the mode's sandbox policy; `null` leaves the choice to Codex.
    pub sandbox_policy: Option<Value>,
    /// More directories a `workspaceWrite` sandbox may write.
    pub extra_roots: Vec<String>,
}

impl Permissions {
    pub fn new(access: Access) -> Self {
        Self {
            access,
            approval_policy: None,
            sandbox_policy: None,
            extra_roots: Vec::new(),
        }
    }

    /// Full access still has Codex ask before commands it deems dangerous; those are
    /// approved for the user unless they set a policy of their own.
    pub(crate) fn approves_commands(&self) -> bool {
        self.access == Access::FullAccess
            && self.approval_policy.is_none()
            && self.sandbox_policy.is_none()
    }

    fn approval(&self) -> Value {
        self.approval_policy
            .clone()
            .unwrap_or_else(|| match self.access {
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
            })
    }

    fn reviewer(&self) -> &'static str {
        match self.access {
            Access::Auto => "auto_review",
            _ => "user",
        }
    }

    fn sandbox(&self) -> Value {
        let mut policy = self.sandbox_policy.clone().unwrap_or_else(|| {
            let mode = match self.access {
                Access::ApprovalRequired => "readOnly",
                Access::AutoAcceptEdits | Access::Auto => "workspaceWrite",
                Access::FullAccess => "dangerFullAccess",
            };
            json!({ "type": mode })
        });
        if policy["type"] == "workspaceWrite" && !self.extra_roots.is_empty() {
            let mut roots = policy["writableRoots"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for root in &self.extra_roots {
                let root = Value::from(root.as_str());
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
            policy["writableRoots"] = roots.into();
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
        let approval = self.approval();
        if !approval.is_null() {
            params.insert("approvalPolicy".to_owned(), approval);
        }
        let sandbox = self.sandbox();
        if !sandbox.is_null() {
            let mode = if sandbox["type"] == "dangerFullAccess" {
                "danger-full-access"
            } else {
                "read-only"
            };
            params.insert("sandbox".to_owned(), mode.into());
        }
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
        permissions.sandbox_policy =
            Some(json!({ "type": "workspaceWrite", "writableRoots": ["/a"] }));
        permissions.extra_roots = vec!["/a".to_owned(), "/b".to_owned()];
        let params = params(&permissions);
        assert_eq!(
            params["sandboxPolicy"]["writableRoots"],
            json!(["/a", "/b"])
        );
        assert_eq!(params["approvalsReviewer"], "auto_review");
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
