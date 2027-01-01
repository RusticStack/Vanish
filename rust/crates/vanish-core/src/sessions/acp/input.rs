//! The prompt of a turn. ACP has no field for instructions, so they travel in front of the
//! message, once, and again when they changed or a compaction removed them.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};
use vanish_acp::{Attachment, AttachmentKind, SessionInfo, prompt_blocks};
use vanish_contracts::{ChatAttachment, ProviderInteractionMode};

use crate::model::TurnInput;
use crate::sessions::attachments::{attachment_path, text_with_attachment_paths};
use crate::sessions::instructions::{
    BROWSER_TOOL_INSTRUCTIONS, DELEGATED_TASK, DEVICE_TOOL_INSTRUCTIONS, Runtime,
    orchestration_instructions, primary_instructions, runtime_instructions,
};
use crate::sessions::mcp::McpSession;
use crate::sessions::mentions::mentions;

const DEFAULT_MODE: &str = "## Vanish interaction mode: Default

Prefer making reasonable assumptions and carrying out the user's request. Ask a concise question only when a missing user decision would materially change the result. Treat this mode as active until Vanish supplies a different interaction-mode instruction.";
const PLAN_MODE: &str = "## Vanish interaction mode: Plan

Investigate with read-only actions and do not edit files or otherwise execute the implementation. Resolve discoverable facts before asking questions. When the requirements are decision complete, return a concrete implementation plan and do not start implementing it. Treat this mode as active until Vanish supplies a different interaction-mode instruction.";
/// agy names every declared tool in each request, so most tools are only found by a search.
const DEFERRED_TOOLS: &str = "Deferred Vanish tools: only core orchestration tools, `tool_search`, and `tool_call` are declared directly. For any Vanish tool not declared directly (including `delegate_task` if omitted, or optional tools like `preview_*`, `html_preview`, `html_render`, `vanish_thread_*`, `vanish_project_*`, `vanish_worktree_*`, pull requests, `schedule_task`, `request_secret`, etc.), call `tool_search` to get its schema and `tool_call({ name, arguments })` to run it.";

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

fn text_block(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

/// The skills the user chose in `text`, as the commands of the agent, and the rest of the text.
/// The agent reads commands only from the very start of a prompt, one after the other. A mention
/// further on stays where it is as well, for the sense of the sentence, and so does one with no
/// words after it, because a prompt needs some.
///
/// `from`: where the words of the user begin.
pub(super) fn skill_commands(
    text: &str,
    from: usize,
    is_skill: impl Fn(&str) -> bool,
) -> (String, &str) {
    let mut names: Vec<&str> = Vec::new();
    let mut rest = text;
    for (at, name) in mentions(text) {
        if at.start < from || !is_skill(name) {
            continue;
        }
        if !names.contains(&name) {
            names.push(name);
        }
        let before = text.len() - rest.len();
        let after = &text[at.end..];
        let words_follow = after.starts_with(char::is_whitespace) && !after.trim().is_empty();
        if text[before..at.start].trim().is_empty() && words_follow {
            rest = after;
        }
    }
    let commands: Vec<String> = names.iter().map(|name| format!("/{name}")).collect();
    (commands.join(" "), rest.trim_start())
}

/// Grok recognizes just one leading skill. A dollar sign in the rest of the
/// prompt can be a shell variable, including one that happens to name a skill.
pub(super) fn grok_skill<'a>(
    text: &'a str,
    from: usize,
    skills: &std::collections::HashSet<&str>,
) -> (String, std::borrow::Cow<'a, str>) {
    let user = text[from..].trim_start();
    if let Some((at, name)) = mentions(user).next()
        && at.start == 0
        && user.starts_with('$')
        && skills.contains(name)
        && user[at.end..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    {
        let rest = &user[at.end..];
        if from == 0 {
            return (String::new(), format!("/{name}{rest}").into());
        }
        // Put it before any quoted handoff so Grok can expand it.
        return (
            format!("/{name}"),
            format!("{}{rest}", &text[..from]).into(),
        );
    }
    (String::new(), text.into())
}

/// Devin understands slash commands in place. Only rewrite the user's prose,
/// never a code sample or an earlier chat quoted in a handoff.
pub(super) fn devin_skills<'a>(
    text: &'a str,
    from: usize,
    skills: &std::collections::HashSet<&str>,
) -> std::borrow::Cow<'a, str> {
    let user = &text[from..];
    let mut result = std::borrow::Cow::Borrowed(text);
    for (at, name) in mentions(user) {
        if skills.contains(name)
            && user[at.clone()].starts_with('$')
            && !vanish_acp::ends_inside_code(&user[..at.start])
        {
            let start = from + at.start;
            result.to_mut().replace_range(start..start + 1, "/");
        }
    }
    result
}

/// A message with its files, ready to be sent.
#[derive(Debug, Default)]
pub(super) struct Message {
    /// Commands that open the prompt, before anything of ours.
    commands: String,
    /// The text with the paths of the attachments.
    text: String,
    attachments: Vec<Value>,
    slash_command: bool,
    instructions: String,
    runtime: String,
}

/// Reads the attachments. The error text is for the user.
pub(super) async fn message(
    (commands, text): (String, std::borrow::Cow<'_, str>),
    attachments: &[ChatAttachment],
    dir: &Path,
    info: &SessionInfo,
) -> Result<Message, String> {
    let text = text.as_ref();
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
        commands,
        text,
        // The first is the text, which the instructions go around.
        attachments: blocks.split_off(1),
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
        turn: &TurnInput,
        mcp: Option<&McpSession>,
    ) -> Self {
        let policy = &turn.runtime_policy;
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
            parts.push(orchestration_instructions().trim().to_owned());
            parts.push(DEFERRED_TOOLS.to_owned());
        }
        if crate::sessions::suggestion::is_delegated(&turn.app_thread) {
            parts.push(DELEGATED_TASK.to_owned());
        }
        if let Some(primary) = turn
            .primary_repository
            .as_ref()
            .and_then(primary_instructions)
        {
            parts.push(primary);
        }
        self.instructions = parts.join("\n\n");
        self.runtime = runtime_instructions(Runtime {
            harness,
            model: Some(&turn.model_selection.model),
            reasoning_effort: info
                .option("thought_level")
                .or_else(|| info.option("thinking"))
                .or_else(|| info.option("reasoning_effort"))
                .or_else(|| info.option("effort"))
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
}

/// What the agent was told in this session and still knows.
#[derive(Debug, Default)]
pub(super) struct Memory {
    compactions: u64,
    instructions: Option<String>,
    runtime: Option<String>,
}

impl Memory {
    /// The blocks of a prompt, and what to pass to [`Self::delivered`] once it arrived.
    pub(super) fn prompt(&self, message: Message) -> (Vec<Value>, Delivery) {
        let news = |text: String, known: &Option<String>| {
            (!message.slash_command && !text.is_empty() && known.as_ref() != Some(&text))
                .then_some(text)
        };
        let instructions = news(message.instructions, &self.instructions);
        let runtime = news(message.runtime, &self.runtime);
        let text = match &instructions {
            Some(instructions) => format!(
                "<vanish_instructions>\n{instructions}\n</vanish_instructions>\n\n\
                 <user_request>\n{}\n</user_request>",
                message.text
            ),
            None => message.text,
        };
        let mut blocks = vec![text_block(
            format!("{} {text}", message.commands).trim_start(),
        )];
        blocks.extend(message.attachments);
        blocks.extend(runtime.as_deref().map(text_block));
        let delivery = Delivery {
            compactions: self.compactions,
            instructions,
            runtime,
        };
        (blocks, delivery)
    }

    /// The agent has taken a prompt in. A compaction since it was sent removed it again.
    pub(super) fn delivered(&mut self, delivery: Delivery) {
        if delivery.compactions != self.compactions {
            return;
        }
        if delivery.instructions.is_some() {
            self.instructions = delivery.instructions;
        }
        if delivery.runtime.is_some() {
            self.runtime = delivery.runtime;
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
    fn grok_only_expands_a_leading_skill_in_user_text() {
        let known = std::collections::HashSet::from(["tree", "plugin:ship"]);
        assert_eq!(
            grok_skill("  $tree check $tree", 0, &known).1,
            "/tree check $tree"
        );
        assert_eq!(grok_skill("$plugin:ship", 0, &known).1, "/plugin:ship");
        for plain in ["$PATH", "echo $tree", "$tree.md", "$tree!", "`$tree`"] {
            assert_eq!(grok_skill(plain, 0, &known).1, plain);
        }
        let (command, text) = grok_skill("Earlier $tree\n$tree test", 14, &known);
        assert_eq!(command, "/tree");
        assert_eq!(text, "Earlier $tree\n test");
    }

    #[test]
    fn devin_skills_only_replace_known_names_in_user_prose() {
        let prefix = "Earlier: $review\n```\n";
        let input = format!(
            "{prefix}Use $review here, skip $PATH and `let x = $review`.\n```sh\necho $review\n```\n$ship"
        );
        let known = std::collections::HashSet::from(["review", "ship"]);
        assert_eq!(
            devin_skills(&input, prefix.len(), &known),
            format!(
                "{prefix}Use /review here, skip $PATH and `let x = $review`.\n```sh\necho $review\n```\n/ship"
            )
        );
    }

    #[test]
    fn chosen_skills_become_the_first_words() {
        let chosen =
            |text, from| skill_commands(text, from, |name| ["review", "ship"].contains(&name));
        let both = "/review /ship".to_owned();
        assert_eq!(
            chosen("$review $ship it, $review", 0),
            (both, "it, $review")
        );
        let one = |rest| ("/review".to_owned(), rest);
        assert_eq!(chosen("$review ", 0), one("$review "));
        assert_eq!(chosen("$review: all", 0), one("$review: all"));
        // The chat went on from another agent, whose words come first.
        let handoff = "Earlier: $ship\n\n$review it";
        assert_eq!(chosen(handoff, 16), one(handoff));
        assert_eq!(
            chosen("for $5 or $other", 0),
            (String::new(), "for $5 or $other")
        );
    }

    #[test]
    fn instructions_are_sent_until_delivered_and_again_after_a_compaction() {
        let mut memory = Memory::default();
        let (first, delivery) = memory.prompt(message("hi"));
        assert_eq!(first.len(), 2);
        assert!(first[0]["text"].as_str().unwrap().contains("Be brief."));
        // Not delivered: a cancelled prompt may have been dropped.
        assert_eq!(memory.prompt(message("hi")).0.len(), 2);
        memory.delivered(delivery.clone());
        assert_eq!(memory.prompt(message("hi")).0, [text_block("hi")]);
        memory.compacted();
        memory.delivered(delivery);
        assert_eq!(memory.prompt(message("hi")).0.len(), 2);
        assert_eq!(
            memory.prompt(message("/compact")).0,
            [text_block("/compact")]
        );
    }
}
