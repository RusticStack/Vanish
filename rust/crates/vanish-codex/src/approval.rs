//! Requests the server waits on: approvals, MCP elicitations and questions.

use std::collections::{BTreeMap, BTreeSet};

use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::elicitation;
use crate::error::Error;
use crate::event::{
    ApprovalKind, ApprovalRequest, Decision, EventKind, McpTool, Question, QuestionOption,
    QuestionRequest, Tool,
};
use crate::items;
use crate::permissions::Access;
use crate::protocol as p;
use crate::session::{FileKinds, Output, Session};

/// Requests Codex may have waiting on the user at once.
const MAX_PENDING: usize = 32;

/// JSON-RPC codes for requests that are answered without asking anyone.
const INVALID_PARAMS: i64 = -32602;
const TOO_MANY_REQUESTS: i64 = -32001;

#[derive(Debug)]
pub(crate) enum Ask {
    /// `item/commandExecution/requestApproval` and `item/fileChange/requestApproval`.
    Item(ApprovalKind),
    Permissions(Value),
    Elicitation(Value),
    /// `execCommandApproval` and `applyPatchApproval`.
    Legacy(ApprovalKind),
    /// The question ids as shown, each with the one Codex gave it.
    Questions(BTreeMap<String, String>),
}

#[derive(Debug)]
pub(crate) struct Pending {
    pub(crate) rpc_id: Value,
    pub(crate) request_id: String,
    pub(crate) thread_id: String,
    pub(crate) turn_id: Option<String>,
    pub(crate) ask: Ask,
}

/// Choices allowed for the rest of the session, per thread and access mode.
pub(crate) type Allowances = std::collections::HashMap<String, (Access, Vec<ApprovalKind>)>;

/// Where a request came from.
struct Origin {
    rpc_id: Value,
    thread_id: String,
    turn_id: String,
}

impl Session {
    pub(crate) fn request(&mut self, id: Value, method: &str, params: Value, out: &mut Output) {
        if self.pending.len() >= MAX_PENDING {
            let message = "Too many Codex requests are already active.".to_owned();
            return Self::refuse(out, id, TOO_MANY_REQUESTS, message);
        }
        macro_rules! read {
            ($type:ty) => {
                match decode::<$type>(&params) {
                    Some(value) => value,
                    None => {
                        let message = format!(
                            "Invalid payload for method '{method}' during 'decode-payload'"
                        );
                        return Self::refuse(out, id, INVALID_PARAMS, message);
                    }
                }
            };
        }
        match method {
            "item/commandExecution/requestApproval" => {
                let ask = read!(p::CommandExecutionRequestApprovalParams);
                self.command_approval(id, ask, out);
            }
            "item/fileChange/requestApproval" => {
                let ask = read!(p::FileChangeRequestApprovalParams);
                self.file_change_approval(id, ask, out);
            }
            "item/permissions/requestApproval" => {
                let ask = read!(p::PermissionsRequestApprovalParams);
                let permissions = params["permissions"].clone();
                self.permissions_approval(id, ask, permissions, out);
            }
            "mcpServer/elicitation/request" => self.elicitation(id, params, out),
            "item/tool/requestUserInput" => {
                let ask = read!(p::ToolRequestUserInputParams);
                self.questions(id, ask, out);
            }
            "execCommandApproval" => {
                let ask = read!(p::ExecCommandApprovalParams);
                self.legacy_command(id, ask, out);
            }
            "applyPatchApproval" => {
                let ask = read!(p::ApplyPatchApprovalParams);
                self.legacy_patch(id, ask, out);
            }
            _ => {
                let message = format!("Method not found: {method}");
                Self::refuse(out, id, crate::error::METHOD_NOT_FOUND, message);
            }
        }
    }

    fn allowed(&self, thread_id: &str, kind: ApprovalKind) -> bool {
        let access = self.permissions_of(thread_id).map(|p| p.access);
        self.allowances
            .get(thread_id)
            .is_some_and(|(granted, kinds)| Some(*granted) == access && kinds.contains(&kind))
    }

    fn allow(&mut self, thread_id: &str, kind: ApprovalKind) {
        let Some(access) = self.permissions_of(thread_id).map(|p| p.access) else {
            return;
        };
        let (granted, kinds) = self
            .allowances
            .entry(thread_id.to_owned())
            .or_insert_with(|| (access, Vec::new()));
        if *granted == access {
            kinds.push(kind);
        }
    }

    /// The turn a request without a turn id belongs to.
    fn turn_of(&self, thread_id: &str) -> Option<String> {
        self.turns
            .iter()
            .find(|(_, turn)| turn.thread_id == thread_id)
            .map(|(id, _)| id.clone())
    }

    fn ask(&mut self, origin: Origin, request: ApprovalRequest, ask: Ask, out: &mut Output) {
        out.emit(
            &origin.thread_id,
            Some(&origin.turn_id),
            EventKind::ApprovalRequested(request.clone()),
        );
        self.pending.push(Pending {
            rpc_id: origin.rpc_id,
            request_id: request.request_id,
            thread_id: origin.thread_id,
            turn_id: Some(origin.turn_id),
            ask,
        });
    }

    fn command_approval(
        &mut self,
        id: Value,
        ask: p::CommandExecutionRequestApprovalParams,
        out: &mut Output,
    ) {
        if !self.turns.contains_key(&ask.turn_id) {
            return Self::failed_handler(out, id, "item/commandExecution/requestApproval");
        }
        let amends_network = ask
            .proposed_network_policy_amendments
            .as_ref()
            .is_some_and(|amendments| !amendments.is_empty());
        // Managed-network asks enforce the user's allowlist, so they still ask.
        if ask.network_approval_context.is_none()
            && !amends_network
            && self
                .permissions_of(&ask.thread_id)
                .is_some_and(crate::permissions::Permissions::approves_commands)
        {
            return Self::reply(out, id, json!({ "decision": "accept" }));
        }
        if self.allowed(&ask.thread_id, ApprovalKind::Command) {
            return Self::reply(out, id, json!({ "decision": "acceptForSession" }));
        }
        let network = ask
            .network_approval_context
            .map(|network| (network.protocol.as_str().to_owned(), network.host));
        let request = approval(
            ask.approval_id.unwrap_or_else(|| ask.item_id.clone()),
            ask.item_id,
            ApprovalKind::Command,
            command_prompt(ask.command.as_deref(), ask.cwd.as_deref(), network),
            ask.reason,
        );
        let origin = Origin {
            rpc_id: id,
            thread_id: ask.thread_id,
            turn_id: ask.turn_id,
        };
        self.ask(origin, request, Ask::Item(ApprovalKind::Command), out);
    }

    fn file_change_approval(
        &mut self,
        id: Value,
        ask: p::FileChangeRequestApprovalParams,
        out: &mut Output,
    ) {
        if !self.turns.contains_key(&ask.turn_id) {
            return Self::failed_handler(out, id, "item/fileChange/requestApproval");
        }
        if self.allowed(&ask.thread_id, ApprovalKind::FileChange) {
            return Self::reply(out, id, json!({ "decision": "acceptForSession" }));
        }
        let changes = self
            .turns
            .get(&ask.turn_id)
            .and_then(|turn| turn.file_changes.get(&ask.item_id))
            .cloned()
            .unwrap_or_default();
        let request = approval(
            ask.item_id.clone(),
            ask.item_id,
            ApprovalKind::FileChange,
            file_change_prompt(changes, ask.grant_root.as_deref()),
            ask.reason,
        );
        let origin = Origin {
            rpc_id: id,
            thread_id: ask.thread_id,
            turn_id: ask.turn_id,
        };
        self.ask(origin, request, Ask::Item(ApprovalKind::FileChange), out);
    }

    fn permissions_approval(
        &mut self,
        id: Value,
        ask: p::PermissionsRequestApprovalParams,
        permissions: Value,
        out: &mut Output,
    ) {
        if !self.turns.contains_key(&ask.turn_id) {
            return Self::failed_handler(out, id, "item/permissions/requestApproval");
        }
        let request = approval(
            ask.item_id.clone(),
            ask.item_id,
            permission_kind(&permissions),
            permission_prompt(&permissions),
            ask.reason,
        );
        let origin = Origin {
            rpc_id: id,
            thread_id: ask.thread_id,
            turn_id: ask.turn_id,
        };
        self.ask(origin, request, Ask::Permissions(permissions), out);
    }

    fn elicitation(&mut self, id: Value, params: Value, out: &mut Output) {
        let thread_id = params["threadId"].as_str().unwrap_or_default().to_owned();
        let turn_id = params["turnId"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| self.turn_of(&thread_id))
            .filter(|turn| self.turns.contains_key(turn));
        let (Some(turn_id), true) = (turn_id, elicitation::can_accept(&params)) else {
            return Self::decline(out, id);
        };
        let server = params["serverName"].as_str().unwrap_or_default();
        if self
            .permissions_of(&thread_id)
            .is_some_and(|p| p.access == Access::FullAccess)
            && !self.ask_servers.iter().any(|name| name == server)
        {
            let response = elicitation::response(&params, Decision::Accept);
            return Self::reply(out, id, response);
        }
        let request_id = match params["elicitationId"].as_str() {
            Some(elicitation_id) if params["mode"] == "url" => elicitation_id.to_owned(),
            _ => format!("mcp-elicitation:{server}"),
        };
        let (app_name, options) = elicitation::describe(&params);
        let mcp = elicitation::persistable_tool(&params).map(|tool| McpTool {
            server: server.to_owned(),
            tool: tool.to_owned(),
        });
        let request = ApprovalRequest {
            request_id: request_id.clone(),
            item_id: Some(request_id),
            kind: ApprovalKind::McpElicitation,
            prompt: params["message"].as_str().map(str::to_owned),
            reason: None,
            app_name: Some(app_name),
            mcp,
            options,
        };
        let origin = Origin {
            rpc_id: id,
            thread_id,
            turn_id,
        };
        self.ask(origin, request, Ask::Elicitation(params), out);
    }

    fn questions(&mut self, id: Value, ask: p::ToolRequestUserInputParams, out: &mut Output) {
        if !self.turns.contains_key(&ask.turn_id) {
            return Self::failed_handler(out, id, "item/tool/requestUserInput");
        }
        let mut ids = BTreeMap::new();
        let questions = ask
            .questions
            .into_iter()
            .enumerate()
            .map(|(index, question)| {
                let question_id =
                    items::or_else(&question.id, || format!("question-{}", index + 1));
                let native = if question.id.trim().is_empty() {
                    question_id.clone()
                } else {
                    question.id.clone()
                };
                ids.insert(question_id.clone(), native);
                Question {
                    id: question_id,
                    header: items::or_else(&question.header, || "Question".to_owned()),
                    question: items::or_else(&question.question, || "Choose an answer.".to_owned()),
                    options: question
                        .options
                        .unwrap_or_default()
                        .into_iter()
                        .enumerate()
                        .map(|(index, option)| QuestionOption {
                            label: items::or_else(&option.label, || {
                                format!("Option {}", index + 1)
                            }),
                            description: items::or_else(&option.description, || {
                                option.label.clone()
                            }),
                            value: None,
                        })
                        .collect(),
                    multi_select: false,
                }
            })
            .collect();
        out.emit(
            &ask.thread_id,
            Some(&ask.turn_id),
            EventKind::QuestionsAsked(QuestionRequest {
                request_id: ask.item_id.clone(),
                item_id: Some(ask.item_id.clone()),
                questions,
                reply_by_message: false,
            }),
        );
        self.pending.push(Pending {
            rpc_id: id,
            request_id: ask.item_id,
            thread_id: ask.thread_id,
            turn_id: Some(ask.turn_id),
            ask: Ask::Questions(ids),
        });
    }

    fn legacy_command(&mut self, id: Value, ask: p::ExecCommandApprovalParams, out: &mut Output) {
        let Some(turn_id) = self.turn_of(&ask.conversation_id) else {
            return Self::failed_handler(out, id, "execCommandApproval");
        };
        if self.allowed(&ask.conversation_id, ApprovalKind::Command) {
            return Self::reply(out, id, json!({ "decision": "approved_for_session" }));
        }
        let command = ask.command.join(" ");
        let request = approval(
            ask.approval_id.unwrap_or_else(|| ask.call_id.clone()),
            ask.call_id,
            ApprovalKind::Command,
            command_prompt(Some(&command), Some(&ask.cwd), None),
            ask.reason,
        );
        let origin = Origin {
            rpc_id: id,
            thread_id: ask.conversation_id,
            turn_id,
        };
        self.ask(origin, request, Ask::Legacy(ApprovalKind::Command), out);
    }

    fn legacy_patch(&mut self, id: Value, ask: p::ApplyPatchApprovalParams, out: &mut Output) {
        let Some(turn_id) = self.turn_of(&ask.conversation_id) else {
            return Self::failed_handler(out, id, "applyPatchApproval");
        };
        if self.allowed(&ask.conversation_id, ApprovalKind::FileChange) {
            return Self::reply(out, id, json!({ "decision": "approved_for_session" }));
        }
        let changes = ask
            .file_changes
            .into_iter()
            .map(|(path, change)| {
                let kind = match change {
                    p::FileChange::Add { .. } => ("add", None),
                    p::FileChange::Delete { .. } => ("delete", None),
                    p::FileChange::Update { move_path, .. } => ("update", move_path),
                    _ => ("update", None),
                };
                (path, kind)
            })
            .collect();
        let request = approval(
            ask.call_id.clone(),
            ask.call_id,
            ApprovalKind::FileChange,
            file_change_prompt(changes, ask.grant_root.as_deref()),
            ask.reason,
        );
        let origin = Origin {
            rpc_id: id,
            thread_id: ask.conversation_id,
            turn_id,
        };
        self.ask(origin, request, Ask::Legacy(ApprovalKind::FileChange), out);
    }

    /// Remembers what a `fileChange` item touches, for the approval that may follow it.
    pub(crate) fn note_file_change(&mut self, turn_id: &str, item_id: &str, tool: &Tool) {
        if let Tool::FileChange { changes, .. } = tool
            && let Some(turn) = self.turns.get_mut(turn_id)
        {
            let kinds = changes
                .iter()
                .map(|change| {
                    let kind = match change.operation {
                        crate::event::FileOperation::Add => "add",
                        crate::event::FileOperation::Delete => "delete",
                        crate::event::FileOperation::Update => "update",
                    };
                    (change.path.clone(), (kind, change.move_path.clone()))
                })
                .collect();
            turn.file_changes.insert(item_id.to_owned(), kinds);
        }
    }

    /// Answers a pending approval with the user's decision.
    pub(crate) fn resolve(
        &mut self,
        request_id: &str,
        decision: Decision,
    ) -> Result<(Value, Value), Error> {
        let pending = self.take(request_id, |ask| !matches!(ask, Ask::Questions(_)))?;
        let always = matches!(
            decision,
            Decision::AcceptForSession | Decision::AcceptAlways
        );
        let response = match pending.ask {
            Ask::Item(kind) => {
                if always {
                    self.allow(&pending.thread_id, kind);
                }
                let decision = match decision {
                    Decision::AcceptAlways => Decision::AcceptForSession,
                    other => other,
                };
                json!({ "decision": decision })
            }
            Ask::Legacy(kind) => {
                if always {
                    self.allow(&pending.thread_id, kind);
                }
                let decision = match decision {
                    Decision::Accept => json!("approved"),
                    Decision::AcceptForSession | Decision::AcceptAlways => {
                        json!("approved_for_session")
                    }
                    Decision::Decline => {
                        json!({ "denied": { "rejection": "User declined the request." } })
                    }
                    Decision::Cancel => json!("abort"),
                };
                json!({ "decision": decision })
            }
            Ask::Permissions(permissions) => match decision {
                Decision::Accept => json!({ "permissions": permissions, "scope": "turn" }),
                Decision::AcceptForSession => {
                    json!({ "permissions": permissions, "scope": "session" })
                }
                _ => json!({ "permissions": {}, "scope": "turn" }),
            },
            Ask::Elicitation(params) => elicitation::response(&params, decision),
            Ask::Questions(_) => Value::Null,
        };
        Ok((pending.rpc_id, response))
    }

    /// Answers pending questions. Answers to questions that were not asked are dropped.
    pub(crate) fn answer(
        &mut self,
        request_id: &str,
        answers: BTreeMap<String, Value>,
    ) -> Result<(Value, Value), Error> {
        let pending = self.take(request_id, |ask| matches!(ask, Ask::Questions(_)))?;
        let Ask::Questions(ids) = pending.ask else {
            return Err(unknown(request_id));
        };
        let answers: Map<String, Value> = answers
            .into_iter()
            .filter_map(|(id, value)| {
                let native = ids.get(&id)?.clone();
                Some((native, json!({ "answers": strings(value) })))
            })
            .collect();
        Ok((pending.rpc_id, json!({ "answers": answers })))
    }

    fn take(&mut self, request_id: &str, wanted: impl Fn(&Ask) -> bool) -> Result<Pending, Error> {
        let index = self
            .pending
            .iter()
            .position(|pending| pending.request_id == request_id && wanted(&pending.ask))
            .ok_or_else(|| unknown(request_id))?;
        Ok(self.pending.remove(index))
    }
}

fn unknown(request_id: &str) -> Error {
    Error::UnknownRequest {
        request_id: request_id.to_owned(),
    }
}

fn decode<T: DeserializeOwned>(params: &Value) -> Option<T> {
    T::deserialize(params).ok()
}

fn strings(value: Value) -> Vec<String> {
    let text = |value: Value| match value {
        Value::String(text) => text,
        other => other.to_string(),
    };
    match value {
        Value::Null => Vec::new(),
        Value::Array(values) => values.into_iter().map(text).collect(),
        other => vec![text(other)],
    }
}

fn approval(
    request_id: String,
    item_id: String,
    kind: ApprovalKind,
    prompt: Option<String>,
    reason: Option<String>,
) -> ApprovalRequest {
    ApprovalRequest {
        request_id,
        item_id: Some(item_id),
        kind,
        prompt,
        reason,
        app_name: None,
        mcp: None,
        options: Vec::new(),
    }
}

fn joined(lines: Vec<String>) -> Option<String> {
    Some(lines.join("\n")).filter(|text| !text.is_empty())
}

fn command_prompt(
    command: Option<&str>,
    cwd: Option<&str>,
    network: Option<(String, String)>,
) -> Option<String> {
    let present = |text: &&str| !text.trim().is_empty();
    let mut lines = Vec::new();
    lines.extend(command.filter(present).map(str::to_owned));
    lines.extend(cwd.filter(present).map(|cwd| format!("cwd {cwd}")));
    lines.extend(network.map(|(protocol, host)| format!("network {protocol} {host}")));
    joined(lines)
}

/// Every path is listed; the approval card scrolls.
fn file_change_prompt(changes: FileKinds, grant_root: Option<&str>) -> Option<String> {
    let mut lines: Vec<String> = changes
        .into_iter()
        .map(|(path, (kind, move_path))| match move_path {
            Some(to) if !to.is_empty() => format!("{kind} {path} -> {to}"),
            _ => format!("{kind} {path}"),
        })
        .collect();
    let root = grant_root.map(str::trim).filter(|root| !root.is_empty());
    lines.extend(root.map(|root| format!("write {root}")));
    joined(lines)
}

/// Codex leaves the legacy `read`/`write` lists out when a path is a glob or a special path.
fn permission_kind(permissions: &Value) -> ApprovalKind {
    let file_system = &permissions["fileSystem"];
    let requests = |access: &str| {
        file_system[access]
            .as_array()
            .is_some_and(|paths| !paths.is_empty())
            || file_system["entries"]
                .as_array()
                .is_some_and(|entries| entries.iter().any(|entry| entry["access"] == access))
    };
    if requests("write") {
        ApprovalKind::FileChange
    } else if requests("read") {
        ApprovalKind::FileRead
    } else {
        ApprovalKind::Command
    }
}

fn path_label(path: &Value) -> String {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let with_subpath = |base: &str, subpath: &Value| match subpath.as_str() {
        Some(subpath) if !subpath.is_empty() => format!("{base}/{subpath}"),
        _ => base.to_owned(),
    };
    match path["type"].as_str() {
        Some("path") => text(&path["path"]),
        Some("glob_pattern") => text(&path["pattern"]),
        _ => {
            let special = &path["value"];
            match special["kind"].as_str() {
                Some("root") => "/ (entire filesystem)".to_owned(),
                Some("slash_tmp") => "/tmp".to_owned(),
                Some("tmpdir") => "temporary directory".to_owned(),
                Some("minimal") => "minimal system paths".to_owned(),
                Some("project_roots") => with_subpath("project roots", &special["subpath"]),
                _ => match special["path"].as_str() {
                    Some(path) if !path.is_empty() => with_subpath(path, &special["subpath"]),
                    _ => "unknown path".to_owned(),
                },
            }
        }
    }
}

fn permission_prompt(permissions: &Value) -> Option<String> {
    let file_system = &permissions["fileSystem"];
    // Codex may list a path both in the legacy lists and in `entries`.
    let mut lines: Vec<String> = Vec::new();
    let mut add = |line: String| {
        if !lines.contains(&line) {
            lines.push(line);
        }
    };
    for access in ["read", "write"] {
        for path in file_system[access].as_array().into_iter().flatten() {
            add(format!("{access} {}", path.as_str().unwrap_or_default()));
        }
    }
    for entry in file_system["entries"].as_array().into_iter().flatten() {
        let access = entry["access"].as_str().unwrap_or_default();
        add(format!("{access} {}", path_label(&entry["path"])));
    }
    if permissions["network"]["enabled"] == true {
        add("network".to_owned());
    }
    joined(lines)
}
