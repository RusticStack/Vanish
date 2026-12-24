//! The prompt of a turn. ACP has no field for instructions, so they travel in front of the
//! message, once, and again when they changed or a compaction removed them.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};
use vanish_acp::{Attachment, AttachmentKind, SessionInfo, prompt_blocks};
use vanish_contracts::{ChatAttachment, ModelSelection, ProviderInteractionMode};

use crate::model::{AppContextNote, RuntimePolicy};
use crate::sessions::attachments::{attachment_path, text_with_attachment_paths};
use crate::sessions::instructions::{
    BROWSER_TOOL_INSTRUCTIONS, DEVICE_TOOL_INSTRUCTIONS, Orchestration, Runtime,
    orchestration_instructions, runtime_instructions,
};
use crate::sessions::mcp::McpSession;

const DEFAULT_MODE: &str = "## T3 Code interaction mode: Default

Prefer making reasonable assumptions and carrying out the user's request. Ask a concise question only when a missing user decision would materially change the result. Treat this mode as active until T3 Code supplies a different interaction-mode instruction.";
const PLAN_MODE: &str = "## T3 Code interaction mode: Plan

Investigate with read-only actions and do not edit files or otherwise execute the implementation. Resolve discoverable facts before asking questions. When the requirements are decision complete, return a concrete implementation plan and do not start implementing it. Treat this mode as active until T3 Code supplies a different interaction-mode instruction.";
/// agy names every declared tool in each request, so most tools are only found by a search.
const DEFERRED_TOOLS: &str = "Deferred T3 tools: only core orchestration tools, `tool_search`, and `tool_call` are declared directly. For any T3 tool not declared directly (including `delegate_task` if omitted, or optional tools like `preview_*`, `device_*`, `html_preview`, `html_render`, `vanish_thread_*`, `vanish_project_*`, `vanish_worktree_*`, pull requests, `schedule_task`, `request_secret`, etc.), call `tool_search` to get its schema and `tool_call({ name, arguments })` to run it.";

static SLASH_COMMAND: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^/[^\s/]+(?:\s|$)").ok());

/// A command of the agent, which must stand alone at the start of the prompt.
pub(super) fn is_slash_command(text: &str) -> bool {
    SLASH_COMMAND
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(text.trim_start()))
}

/// The message exactly asks for a compaction.
pub(super) fn is_compaction(text: &str, attachments: &[ChatAttachment]) -> bool {
    attachments.is_empty() && text.trim().eq_ignore_ascii_case("/compact")
}

fn notes_blocks(notes: &[AppContextNote]) -> impl Iterator<Item = Value> + '_ {
    notes.iter().map(|note| {
        let updated_at = match &note.updated_at {
            Some(at) => format!(" updated_at=\"{at}\""),
            None => String::new(),
        };
        let AppContextNote { key, text, .. } = note;
        text_block(&format!(
            "<external_{key}{updated_at}>{text}</external_{key}>"
        ))
    })
}

fn text_block(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

/// A message with its files, ready to be sent.
#[derive(Debug, Default)]
pub(super) struct Message {
    /// The text with the paths of the attachments.
    text: String,
    attachments: Vec<Value>,
    notes: Vec<AppContextNote>,
    slash_command: bool,
    instructions: String,
    runtime: String,
}

/// Reads the attachments. The error text is for the user.
pub(super) async fn message(
    text: &str,
    attachments: &[ChatAttachment],
    notes: &[AppContextNote],
    dir: &Path,
    info: &SessionInfo,
) -> Result<Message, String> {
    let slash_command = is_slash_command(text);
    let text = text_with_attachment_paths(text, attachments, dir)
        .trim()
        .to_owned();
    let mut files = Vec::with_capacity(attachments.len());
    for attachment in attachments {
        let (kind, id, name, mime_type, pasted_text) = match attachment {
            ChatAttachment::Image(image) => (
                AttachmentKind::Image,
                &image.id,
                &image.name,
                &image.mime_type,
                false,
            ),
            ChatAttachment::File(file) => (
                AttachmentKind::File,
                &file.id,
                &file.name,
                &file.mime_type,
                file.source.is_some(),
            ),
            ChatAttachment::Unknown(_) => continue,
        };
        files.push(Attachment {
            kind,
            name: name.clone(),
            mime_type: mime_type.clone(),
            path: attachment_path(dir, attachment)
                .ok_or_else(|| format!("Invalid attachment id '{id}'"))?,
            pasted_text,
        });
    }
    if text.is_empty() {
        return Err("ACP turn requires non-empty text or attachments".into());
    }
    let capabilities = &info.agent["agentCapabilities"]["promptCapabilities"];
    let mut blocks = prompt_blocks(&text, &files, capabilities)
        .await
        .map_err(|error| error.to_string())?;
    Ok(Message {
        text,
        // The first is the text, which the instructions go around.
        attachments: blocks.split_off(1),
        notes: if slash_command {
            Vec::new()
        } else {
            notes.to_vec()
        },
        slash_command,
        ..Message::default()
    })
}

impl Message {
    /// Adds what the agent is told about this app and the session.
    pub(super) fn with_instructions(
        mut self,
        harness: &str,
        info: &SessionInfo,
        selection: &ModelSelection,
        policy: &RuntimePolicy,
        mcp: Option<&McpSession>,
    ) -> Self {
        let mut parts = vec![
            match policy.interaction_mode {
                ProviderInteractionMode::Plan => PLAN_MODE,
                ProviderInteractionMode::Default => DEFAULT_MODE,
            }
            .to_owned(),
        ];
        if let Some(mcp) = mcp {
            if mcp.browser_tools {
                parts.push(BROWSER_TOOL_INSTRUCTIONS.trim().to_owned());
            }
            if mcp.device_tools {
                parts.push(DEVICE_TOOL_INSTRUCTIONS.to_owned());
            }
            let orchestration = orchestration_instructions(Orchestration {
                native_subagents: true,
                theme_routing: false,
                widget_routing: false,
            });
            parts.push(orchestration.trim().to_owned());
            parts.push(DEFERRED_TOOLS.to_owned());
        }
        self.instructions = parts.join("\n\n");
        self.runtime = runtime_instructions(Runtime {
            harness,
            model: Some(&selection.model),
            model_name: None,
            reasoning_effort: info
                .option("thought_level")
                .and_then(|option| option["currentValue"].as_str()),
            without_pull_request_linking: super::settings::carries_system_prompt(info),
            policy: Some(policy),
        });
        self
    }
}

/// What a prompt tells the agent for the first time.
#[derive(Debug, Default, Clone)]
pub(super) struct Delivery {
    compactions: u64,
    instructions: Option<String>,
    runtime: Option<String>,
    notes: Vec<AppContextNote>,
}

/// What the agent was told in this session and still knows.
#[derive(Debug, Default)]
pub(super) struct Memory {
    compactions: u64,
    instructions: Option<String>,
    runtime: Option<String>,
    notes: HashMap<String, String>,
}

impl Memory {
    /// The blocks of a prompt, and what to pass to [`Self::delivered`] once it arrived.
    pub(super) fn prompt(&self, message: Message) -> (Vec<Value>, Delivery) {
        let notes: Vec<AppContextNote> = message
            .notes
            .into_iter()
            .filter(|note| self.notes.get(&note.key) != Some(&note.text))
            .collect();
        let news = |text: String, known: &Option<String>| {
            (!message.slash_command && !text.is_empty() && known.as_ref() != Some(&text))
                .then_some(text)
        };
        let instructions = news(message.instructions, &self.instructions);
        let runtime = news(message.runtime, &self.runtime);
        let mut blocks: Vec<Value> = notes_blocks(&notes).collect();
        blocks.push(match &instructions {
            Some(instructions) => text_block(&format!(
                "<vanish_instructions>\n{instructions}\n</vanish_instructions>\n\n\
                 <user_request>\n{}\n</user_request>",
                message.text
            )),
            None => text_block(&message.text),
        });
        blocks.extend(message.attachments);
        blocks.extend(runtime.as_deref().map(text_block));
        let delivery = Delivery {
            compactions: self.compactions,
            instructions,
            runtime,
            notes,
        };
        (blocks, delivery)
    }

    /// The agent has taken a prompt in. A compaction since it was sent removed it again.
    pub(super) fn delivered(&mut self, delivery: Delivery, with_notes: bool) {
        if delivery.compactions != self.compactions {
            return;
        }
        if delivery.instructions.is_some() {
            self.instructions = delivery.instructions;
        }
        if delivery.runtime.is_some() {
            self.runtime = delivery.runtime;
        }
        if with_notes {
            self.notes
                .extend(delivery.notes.into_iter().map(|note| (note.key, note.text)));
        }
    }

    /// The agent replaced its history with a summary.
    pub(super) fn compacted(&mut self) {
        *self = Self {
            compactions: self.compactions + 1,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> Message {
        Message {
            text: text.into(),
            instructions: "Be brief.".into(),
            runtime: "<runtime_info>".into(),
            slash_command: is_slash_command(text),
            ..Message::default()
        }
    }

    #[test]
    fn instructions_are_sent_until_delivered_and_again_after_a_compaction() {
        let mut memory = Memory::default();
        let (first, delivery) = memory.prompt(message("hi"));
        assert_eq!(first.len(), 2);
        assert!(first[0]["text"].as_str().unwrap().contains("Be brief."));
        // Not delivered: a cancelled prompt may have been dropped.
        assert_eq!(memory.prompt(message("hi")).0.len(), 2);
        memory.delivered(delivery.clone(), true);
        assert_eq!(memory.prompt(message("hi")).0, [text_block("hi")]);
        memory.compacted();
        memory.delivered(delivery, true);
        assert_eq!(memory.prompt(message("hi")).0.len(), 2);
        assert_eq!(
            memory.prompt(message("/compact")).0,
            [text_block("/compact")]
        );
    }
}
