//! One answer from `agy acp` in an empty folder, where any use of a tool ends the request.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tokio::sync::mpsc::Receiver;
use tokio_util::sync::CancellationToken;
use vanish_acp::event::{Event, EventKind, FailureClass, TurnStatus};
use vanish_acp::{Launch, RuntimeMode, Session, SessionOptions};
use vanish_contracts::{ModelSelection, ProviderOptionSelectionValue};
use vanish_git::text::{js_trim, utf16_len};

use crate::{Error, Request, in_time, reply};

const TIMEOUT: Duration = Duration::from_secs(180);
const MAX_ANSWER: usize = 128_000;
const MAX_SETTINGS: u64 = 64_000;
/// Stands for the model the account advertises.
const DEFAULT_MODEL: &str = "antigravity-default";
const SIGN_IN: &str = "Sign in to Antigravity in Settings before you continue.";

/// An Antigravity account.
#[derive(Debug, Clone)]
pub struct Antigravity {
    pub launch: Launch,
    /// The folder with `agy`'s `config` folder for this account.
    pub settings: PathBuf,
    /// The folder `agy` keeps this account's sessions in.
    pub data: PathBuf,
    /// The model the account advertises as its default.
    pub default_model: Option<String>,
}

/// Whether the profile has no hooks and MCP servers of its own: they would run before a request
/// for a tool could be refused.
async fn is_bare(settings: &Path) -> bool {
    for (name, key) in [("hooks.json", "hooks"), ("mcp_config.json", "mcpServers")] {
        let path = settings.join("config").join(name);
        let Ok(info) = tokio::fs::metadata(&path).await else {
            continue;
        };
        if !info.is_file() || info.len() > MAX_SETTINGS {
            return false;
        }
        let Ok(text) = tokio::fs::read_to_string(&path).await else {
            return false;
        };
        // `agy` writes an empty file before there is any server.
        if js_trim(&text).is_empty() {
            continue;
        }
        let is_empty = serde_json::from_str::<Value>(&text).is_ok_and(|content| {
            let entries = match content.get(key) {
                None | Some(Value::Null) => &content,
                Some(entries) => entries,
            };
            entries.as_object().is_some_and(serde_json::Map::is_empty)
        });
        if !is_empty {
            return false;
        }
    }
    true
}

/// Whether the folder holds nothing but the empty skill folders `agy` makes when it starts.
fn is_untouched(root: &Path) -> std::io::Result<bool> {
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        if !entry.file_type()?.is_dir() || (name != ".agents" && name != ".gemini") {
            return Ok(false);
        }
        for inner in std::fs::read_dir(entry.path())? {
            let inner = inner?;
            if !inner.file_type()?.is_dir()
                || inner.file_name() != "skills"
                || std::fs::read_dir(inner.path())?.next().is_some()
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Removes the saved session of a finished request, so that it is no chat of the user's. Only
/// files that appeared `since` the request began are ours.
async fn forget(data: &Path, session: &str, since: SystemTime) -> std::io::Result<()> {
    let mut ours = Vec::new();
    for kind in ["db", "db-wal", "db-shm", "db-journal", "meta"] {
        let path = data.join("conversations").join(format!("{session}.{kind}"));
        if let Ok(info) = tokio::fs::metadata(&path).await {
            if info.created()? < since {
                return Ok(());
            }
            ours.push(path);
        }
    }
    if ours.is_empty() {
        return Ok(());
    }
    for path in ours {
        tokio::fs::remove_file(path).await?;
    }
    let brain = data.join("brain").join(session);
    if brain.is_dir() {
        tokio::fs::remove_dir_all(brain).await?;
    }
    let notes = data.join("annotations").join(format!("{session}.pbtxt"));
    if notes.is_file() {
        tokio::fs::remove_file(notes).await?;
    }
    Ok(())
}

fn is_session_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.get_version_num() == 4) && id.len() == 36
}

/// The listed model an older `agy`'s name belongs to: `gemini-3.8-flash-high` is now
/// `gemini-3.8-flash` with a thinking option.
fn family<'a>(listed: &'a [String], model: &str) -> Option<&'a str> {
    listed
        .iter()
        .filter(|family| {
            model
                .strip_prefix(family.as_str())
                .is_some_and(|rest| rest.starts_with('-'))
        })
        .max_by_key(|family| family.len())
        .map(String::as_str)
}

/// The values of a select option, which may be in groups.
fn values(option: &Value) -> impl Iterator<Item = &str> {
    let entries = option["options"].as_array().into_iter().flatten();
    entries
        .flat_map(|entry| match entry["options"].as_array() {
            Some(group) => group.as_slice(),
            None => std::slice::from_ref(entry),
        })
        .filter_map(|entry| entry["value"].as_str())
}

struct Talk<'a> {
    account: &'a Antigravity,
    selection: &'a ModelSelection,
    request: &'a Request,
}

impl Talk<'_> {
    fn error(&self, detail: &str) -> Error {
        self.request.operation.error(detail)
    }

    fn failed(&self, error: &vanish_acp::Error) -> Error {
        tracing::warn!(%error, "antigravity text generation failed");
        self.error(match error {
            vanish_acp::Error::AuthRequired(_) => SIGN_IN,
            _ => "Antigravity text generation failed.",
        })
    }

    async fn select_model(&self, session: &Session) -> Result<(), Error> {
        let info = session.info().await.map_err(|error| self.failed(&error))?;
        let listed: Vec<String> = info.models().into_iter().map(|model| model.id).collect();
        let current = info.current_model();
        let known = |model: &str| {
            let is_listed = listed.iter().find(|listed| *listed == model);
            is_listed
                .map(String::as_str)
                .or_else(|| family(&listed, model))
        };
        let chosen = &self.selection.model;
        let model = if chosen.is_empty() || chosen == DEFAULT_MODEL {
            match self.account.default_model.as_deref().and_then(known) {
                Some(model) if Some(model) != current => model,
                _ => return Ok(()),
            }
        } else {
            known(chosen).unwrap_or(chosen)
        };
        session
            .set_config_option("model", model)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "could not select the Antigravity model");
                self.error("Could not select the Antigravity model for text generation.")
            })
    }

    async fn select_thinking(&self, session: &Session) -> Result<(), Error> {
        let Some(saved) = self.selection.options.as_ref() else {
            return Ok(());
        };
        let info = session.info().await.map_err(|error| self.failed(&error))?;
        let options = info.config_options.as_array().into_iter().flatten();
        let thinking = options
            .into_iter()
            .find(|option| option["category"] == "thought_level")
            .filter(|option| option["type"] == "select");
        let Some((thinking, id)) = thinking.and_then(|o| Some((o, o["id"].as_str()?))) else {
            return Ok(());
        };
        let level = saved.0.iter().find(|option| option.id == id);
        if let Some(ProviderOptionSelectionValue::Text(level)) = level.map(|option| &option.value)
            && values(thinking).any(|value| value == level.as_str())
        {
            match session.set_config_option(id, level).await {
                Err(error) if error.rpc_code() == Some(-32602) => {
                    tracing::debug!(id, level, "Antigravity refused the saved thinking level");
                }
                result => result.map_err(|error| self.failed(&error))?,
            }
        }
        Ok(())
    }

    /// What the model says, until its turn ends.
    async fn listen(&self, events: &mut Receiver<Event>) -> Result<String, Error> {
        let mut answer = String::new();
        let mut length = 0;
        while let Some(event) = events.recv().await {
            match event.kind {
                EventKind::TextDelta { delta, .. } => {
                    length += utf16_len(&delta);
                    if length > MAX_ANSWER {
                        return Err(
                            self.error("Antigravity text generation exceeded the output limit.")
                        );
                    }
                    answer.push_str(&delta);
                }
                EventKind::ToolStarted(_)
                | EventKind::ToolOutputDelta { .. }
                | EventKind::ToolFinished(_) => {
                    return Err(
                        self.error("Antigravity attempted tool work during text generation.")
                    );
                }
                EventKind::ApprovalRequested(_) => {
                    return Err(self.error(
                        "Antigravity text generation requested a tool permission or user input.",
                    ));
                }
                EventKind::QuestionsAsked(_) => {
                    return Err(self.error("Antigravity text generation requested user input."));
                }
                EventKind::TurnEnded {
                    status, failure, ..
                } => {
                    return match status {
                        TurnStatus::Completed => Ok(js_trim(&answer).to_owned()),
                        TurnStatus::Interrupted => {
                            Err(self.error("Antigravity text generation was cancelled."))
                        }
                        TurnStatus::Failed => {
                            let is_sign_in =
                                failure.is_some_and(|f| f.class == FailureClass::PermissionError);
                            Err(self.error(if is_sign_in {
                                SIGN_IN
                            } else {
                                "Antigravity text generation failed."
                            }))
                        }
                    };
                }
                _ => {}
            }
        }
        Err(self.error("Antigravity text generation failed."))
    }

    /// `slot` keeps the session for the caller to close, however this ends.
    async fn answer(&self, cwd: &Path, slot: &mut Option<Session>) -> Result<String, Error> {
        let mut options = SessionOptions::new(self.account.launch.clone(), cwd);
        options.policy.runtime_mode = RuntimeMode::ApprovalRequired;
        options.serves_files = false;
        let (session, mut events) = Session::start(options)
            .await
            .map_err(|error| self.failed(&error))?;
        let session = slot.insert(session);
        if !is_session_id(session.id()) {
            return Err(self.error("Antigravity returned an invalid text helper session ID."));
        }
        self.select_model(session).await?;
        self.select_thinking(session).await?;
        let text = format!(
            "Use only the input below. Do not use tools, read or write files, run commands, or ask questions.\nReturn only the requested JSON object.\n\n{}",
            self.request.prompt
        );
        // Only the answer is timed: the program can take longer than that to start.
        in_time(self.request.operation, self.request.limit, async {
            session
                .prompt(vec![json!({"type": "text", "text": text})])
                .await
                .map_err(|error| self.failed(&error))?;
            self.listen(&mut events).await
        })
        .await
    }
}

pub(crate) async fn run(
    account: &Antigravity,
    selection: &ModelSelection,
    request: &Request,
    stop: &CancellationToken,
) -> Result<Value, Error> {
    let talk = Talk {
        account,
        selection,
        request,
    };
    if !is_bare(&account.settings).await {
        return Err(talk.error("Antigravity text generation is unavailable for profiles with global hooks or MCP configuration. Select another system model."));
    }
    let since = SystemTime::now();
    let failed = |_: std::io::Error| talk.error("Antigravity text generation failed.");
    let folder = tempfile::Builder::new()
        .prefix("vanish-antigravity-text-")
        .tempdir()
        .map_err(failed)?;
    let cwd = dunce::canonicalize(folder.path()).map_err(failed)?;

    let mut session = None;
    let answer = tokio::select! {
        () = stop.cancelled() => Err(talk.error("Antigravity text generation was cancelled.")),
        answer = tokio::time::timeout(TIMEOUT, talk.answer(&cwd, &mut session)) => answer
            .unwrap_or_else(|_| Err(talk.error("Antigravity text generation timed out."))),
    };
    if let Some(session) = session {
        let id = session.id().to_owned();
        session.close().await;
        if is_session_id(&id)
            && let Err(error) = forget(&account.data, &id, since).await
        {
            tracing::warn!(%error, "could not remove temporary Antigravity session files");
        }
    }
    let answer = answer?;
    if !is_untouched(&cwd).map_err(failed)? {
        return Err(talk.error("Antigravity wrote files during text generation."));
    }
    if answer.is_empty() {
        return Err(talk.error("Antigravity returned empty text generation output."));
    }
    serde_json::from_str(reply::json_object(&answer))
        .map_err(|_| request.operation.invalid_answer("Antigravity"))
}
