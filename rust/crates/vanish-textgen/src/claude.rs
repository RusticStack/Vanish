//! One answer from `claude -p`, without tools, hooks, MCP servers or a saved session.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use regex::Regex;
use serde_json::{Map, Value, json};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::run::{Command, Output};
use crate::{Attachment, Error, Request};

const TIMEOUT: Duration = Duration::from_secs(180);
const UNSAVED: &str = "--no-session-persistence";

/// A Claude account and what the chosen model means for Claude Code.
#[derive(Debug, Clone)]
pub struct Claude {
    pub executable: PathBuf,
    /// The whole environment of the account's program.
    pub env: BTreeMap<String, String>,
    /// The name Claude Code knows the model by.
    pub model: String,
    pub effort: Option<String>,
    /// Set only when the user chose; else Claude Code's own default applies.
    pub thinking: Option<bool>,
    pub fast_mode: bool,
    pub ultracode: Option<bool>,
    /// The settings of a `--settings` launch argument.
    pub settings: Map<String, Value>,
}

/// Models that failed with images and then answered without them.
pub(crate) type TextOnly = Mutex<HashSet<String>>;

fn settings(claude: &Claude) -> Value {
    let mut settings = claude.settings.clone();
    settings.insert("disableAllHooks".into(), true.into());
    if let Some(thinking) = claude.thinking {
        settings.insert("alwaysThinkingEnabled".into(), thinking.into());
    }
    if claude.fast_mode {
        settings.insert("fastMode".into(), true.into());
    }
    if let Some(ultracode) = claude.ultracode {
        settings.insert("ultracode".into(), ultracode.into());
    }
    settings.into()
}

/// An administrator's MCP file isolates the servers and makes Claude Code refuse our flag.
fn has_managed_mcp() -> bool {
    let path = if cfg!(windows) {
        r"C:\Program Files\ClaudeCode\managed-mcp.json"
    } else {
        "/etc/claude-code/managed-mcp.json"
    };
    Path::new(path).exists()
}

async fn image_blocks(attachments: &[Attachment]) -> Vec<Value> {
    let mut blocks = Vec::new();
    for attachment in attachments {
        let Some(path) = &attachment.image else {
            continue;
        };
        if let Ok(bytes) = tokio::fs::read(path).await {
            blocks.push(json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": vanish_claude::message::image_type(&bytes)
                        .unwrap_or(&attachment.mime_type),
                    "data": STANDARD.encode(&bytes),
                },
            }));
        }
    }
    blocks
}

/// What Claude reports on stdout as an error; stderr may hold only a wrapper's notices.
fn reported_error(stdout: &str) -> Option<String> {
    let output: Value = serde_json::from_str(stdout).ok()?;
    let messages = match &output {
        Value::Array(messages) => messages.as_slice(),
        message => std::slice::from_ref(message),
    };
    let error = |message: &Value| -> Option<String> {
        if message["is_error"] != true {
            return None;
        }
        // Only a finished turn has a result; the others list their errors.
        let text = match message.get("result") {
            Some(result) => result.as_str()?.to_owned(),
            None => {
                let errors: Vec<&str> = message["errors"]
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|error| !error.starts_with("[ede_diagnostic]"))
                    .collect();
                errors.join("\n")
            }
        };
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    messages.iter().rev().find_map(error)
}

struct Run<'a> {
    claude: &'a Claude,
    request: &'a Request,
    settings: String,
    deadline: Instant,
    stop: &'a CancellationToken,
}

impl Run<'_> {
    async fn command(&self, images: Option<&str>, unsaved: bool) -> Result<Output, Error> {
        let claude = self.claude;
        // Older installations have a script instead of a program.
        let is_script = matches!(
            claude.executable.extension().and_then(|e| e.to_str()),
            Some("js" | "mjs")
        );
        let mut args = Vec::new();
        let program = if is_script {
            args.push(claude.executable.clone().into_os_string());
            "node".into()
        } else {
            claude.executable.clone()
        };
        let mut add = |more: &[&str]| args.extend(more.iter().map(Into::into));
        add(&["-p"]);
        // Images are accepted only as blocks of a stream-json message.
        if images.is_some() {
            add(&["--input-format", "stream-json"]);
            add(&["--output-format", "stream-json", "--verbose"]);
        } else {
            add(&["--output-format", "json"]);
        }
        add(&[
            "--json-schema",
            self.request.schema,
            "--model",
            &claude.model,
        ]);
        if let Some(effort) = &claude.effort {
            add(&["--effort", effort]);
        }
        add(&["--settings", &self.settings, "--tools", ""]);
        add(&["--disable-slash-commands"]);
        if unsaved {
            add(&[UNSAVED]);
        }
        if !has_managed_mcp() {
            add(&["--strict-mcp-config"]);
        }
        add(&["--permission-mode", "dontAsk"]);
        let stdin = images.unwrap_or(&self.request.prompt);
        let command = Command {
            label: "Claude",
            program,
            args,
            cwd: &self.request.cwd,
            clear_env: true,
            env: claude
                .env
                .iter()
                .map(|(name, value)| (name.into(), Some(value.into())))
                .collect(),
            stdin: Some(stdin.as_bytes().to_vec()),
        };
        let mut output = command
            .run(self.request.operation, self.deadline, self.stop)
            .await?;
        if images.is_some() {
            // One message per line; the result is the last.
            let last = output.stdout.trim().rsplit('\n').next();
            output.stdout = last.unwrap_or_default().to_owned();
        }
        Ok(output)
    }

    async fn attempt(&self, images: Option<&str>) -> Result<Output, Error> {
        let output = self.command(images, true).await?;
        // Claude Code before 2.0.63 refuses the flag without running.
        let refused = format!("error: unknown option '{UNSAVED}'");
        if !output.succeeded() && output.stderr.contains(&refused) {
            return self.command(images, false).await;
        }
        Ok(output)
    }
}

/// Only a refusal of images as such, not one of their size or number.
fn refuses_images(output: &Output) -> bool {
    static REFUSAL: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r"(?i)image[^\n]*(?:not support|unsupported)|(?:not support|unsupported)[^\n]*image",
        )
        .ok()
    });
    let said = format!("{}\n{}", output.stdout, output.stderr);
    REFUSAL.as_ref().is_some_and(|re| re.is_match(&said))
}

pub(crate) async fn run(
    claude: &Claude,
    request: &Request,
    text_only: &TextOnly,
    stop: &CancellationToken,
) -> Result<Value, Error> {
    let remembered = || text_only.lock().unwrap_or_else(PoisonError::into_inner);
    let skips_images = remembered().contains(&claude.model);
    let blocks = if skips_images {
        Vec::new()
    } else {
        image_blocks(&request.attachments).await
    };
    let images = (!blocks.is_empty()).then(|| {
        let mut content = vec![json!({"type": "text", "text": request.prompt})];
        content.extend(blocks);
        let message = json!({
            "type": "user",
            "message": {"role": "user", "content": content},
        });
        format!("{message}\n")
    });
    let run = Run {
        claude,
        request,
        settings: settings(claude).to_string(),
        deadline: Instant::now() + TIMEOUT,
        stop,
    };
    let mut output = run.attempt(images.as_deref()).await?;
    if images.is_some() && !output.succeeded() {
        // Models behind other endpoints may read text only.
        let with_images = std::mem::replace(&mut output, run.attempt(None).await?);
        if output.succeeded() && refuses_images(&with_images) {
            remembered().insert(claude.model.clone());
        }
    }
    let operation = request.operation;
    if !output.succeeded() {
        let reported = reported_error(&output.stdout);
        return Err(output.failure(operation, "Claude", reported));
    }
    let unexpected = || operation.error("Claude CLI returned unexpected output format.");
    let mut output: Value = serde_json::from_str(&output.stdout).map_err(|_| unexpected())?;
    let answer = match &mut output {
        Value::Object(result) => result.get_mut("structured_output").ok_or_else(unexpected)?,
        Value::Array(messages) if messages.iter().all(|m| m["type"].is_string()) => messages
            .iter_mut()
            .rfind(|message| message["type"] == "result")
            .and_then(|result| result.get_mut("structured_output"))
            .ok_or_else(|| operation.invalid_answer("Claude"))?,
        _ => return Err(unexpected()),
    };
    Ok(answer.take())
}
