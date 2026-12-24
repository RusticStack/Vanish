//! The user message of a prompt: skill mentions as the program's commands, attachments, and the
//! app's context notes (`makeClaudeUserMessageWithAttachments`, `ClaudeSkillDispatch.ts`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use vanish_claude::message::{Attachment, AttachmentBudget, AttachmentKind, UserMessage};
use vanish_contracts::ChatAttachment;

use super::model::is_slash_command;
use crate::model::{AppContextNote, ProviderError, ProviderErrorKind};
use crate::sessions::attachments::{attachment_path, text_with_attachment_paths};

/// A skill the app found for the thread's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub path: String,
    /// Claude's own Skill tool refuses it.
    pub user_invocation_only: bool,
}

/// `$name` in prose. The trailing boundary is checked by hand.
#[allow(
    clippy::expect_used,
    reason = "the pattern is a constant; a test compiles it"
)]
static MENTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:^|\s|[\p{P}\p{S}&&[\x{3000}-\x{303F}\x{FF00}-\x{FFEF}،؛؟۔]])[*~]*(\p{Sc}([a-zA-Z0-9][a-zA-Z0-9_-]*(?::[a-zA-Z0-9_-]+)*))",
    )
    .expect("constant pattern")
});

fn ends_here(rest: &str) -> bool {
    let rest = rest.trim_start_matches([
        '*', '~', '.', ',', ';', ':', '!', '?', '…', ')', ']', '}', '"', '\'', '’', '”', '»', '`',
    ]);
    rest.chars().next().is_none_or(|c| {
        c.is_whitespace() || matches!(c, '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}' | '،' | '؛' | '؟' | '۔')
    })
}

struct Mention<'a> {
    name: &'a str,
    skill: &'a Skill,
    start: usize,
    end: usize,
}

struct Dispatch {
    /// The whole prompt with mentions as `/name`; `None` when the mention opens it.
    leading: Option<String>,
    /// `/name` and what follows it: the message's last text block, which alone is expanded.
    command: String,
}

/// Claude expands a skill only when `/name` starts the last text block.
fn dispatch(prompt: &str, skills: &HashMap<String, Skill>, from: usize) -> Option<Dispatch> {
    let mentions: Vec<Mention<'_>> = MENTION
        .captures_iter(prompt)
        .filter_map(|found| {
            let token = found.get(1)?;
            let name = found.get(2)?.as_str();
            if token.start() < from || !ends_here(&prompt[token.end()..]) {
                return None;
            }
            Some(Mention {
                name,
                skill: skills.get(name)?,
                start: token.start(),
                end: token.end(),
            })
        })
        .collect();
    let last = mentions.last()?;
    // Only the last skill is expanded: an earlier one Claude may not invoke gets its file.
    let mut annotated = vec![last.name];
    let mut inline = String::new();
    let mut cursor = 0;
    for mention in &mentions {
        inline.push_str(&prompt[cursor..mention.start]);
        inline.push('/');
        inline.push_str(mention.name);
        if mention.skill.user_invocation_only && !annotated.contains(&mention.name) {
            inline.push_str(&format!(
                " [The user invoked this skill. Follow the instructions at: {}]",
                mention.skill.path
            ));
            annotated.push(mention.name);
        }
        cursor = mention.end;
    }
    inline.push_str(&prompt[cursor..]);
    let trailing = &prompt[last.end..];
    // Claude splits a command name on whitespace.
    let separator = if trailing.chars().next().is_some_and(|c| !c.is_whitespace()) {
        " "
    } else {
        ""
    };
    Some(Dispatch {
        leading: (!prompt[..last.start].trim().is_empty()).then(|| inline.trim_end().to_owned()),
        command: format!("/{}{separator}{trailing}", last.name)
            .trim_end()
            .to_owned(),
    })
}

/// Whether the text may name a skill, so the app's skills are worth loading.
pub(super) fn mentions_skill(text: &str) -> bool {
    MENTION.is_match(text)
}

pub(super) fn calls_skill(text: &str, skills: &HashMap<String, Skill>) -> bool {
    dispatch(text, skills, 0).is_some()
}

pub(super) fn is_goal_command(text: &str, attachments: &[ChatAttachment]) -> bool {
    attachments.is_empty()
        && text
            .trim()
            .strip_prefix("/goal")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

fn digest(text: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(text.as_bytes()))
}

/// The notes the conversation has not been told, or was told otherwise.
pub(super) fn unseen<'a>(
    notes: &'a [AppContextNote],
    seen: Option<&IndexMap<String, String>>,
) -> Vec<&'a AppContextNote> {
    notes
        .iter()
        .filter(|note| seen.and_then(|s| s.get(&note.key)) != Some(&digest(&note.text)))
        .collect()
}

/// What to remember once `notes` were delivered.
pub(super) fn digests(notes: &[AppContextNote]) -> IndexMap<String, String> {
    notes
        .iter()
        .map(|note| (note.key.clone(), digest(&note.text)))
        .collect()
}

pub(super) struct Prompt<'a> {
    /// The text with the words of the model's effort, when it has any.
    pub text: &'a str,
    /// What the user wrote, without the handoff context before it.
    pub user_text: &'a str,
    pub attachments: &'a [ChatAttachment],
    pub attachments_dir: &'a Path,
    pub skills: Option<&'a HashMap<String, Skill>>,
    /// Only the notes to be sent now.
    pub notes: &'a [&'a AppContextNote],
    pub uuid: Option<String>,
    /// Set for a steer.
    pub priority: Option<&'a str>,
}

fn files(prompt: &Prompt<'_>) -> Vec<Attachment> {
    prompt
        .attachments
        .iter()
        .filter_map(|attachment| {
            let (kind, id, mime_type) = match attachment {
                ChatAttachment::Image(image) => {
                    (AttachmentKind::Image, &image.id, &image.mime_type)
                }
                ChatAttachment::File(file) => (AttachmentKind::File, &file.id, &file.mime_type),
                ChatAttachment::Unknown(_) => return None,
            };
            let path: PathBuf = attachment_path(prompt.attachments_dir, attachment)?;
            Some(Attachment {
                id: id.clone(),
                kind,
                path,
                mime_type: mime_type.clone(),
            })
        })
        .collect()
}

fn text_block(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

/// The content as blocks, with `first` before them.
fn prepend(message: &mut Value, first: Vec<Value>, budget: &mut AttachmentBudget) {
    if first.is_empty() {
        return;
    }
    budget.bytes_used += json!(first).to_string().len() as u64;
    let content = &mut message["message"]["content"];
    let mut blocks = first;
    match content.take() {
        Value::String(text) => blocks.push(text_block(&text)),
        Value::Array(rest) => blocks.extend(rest),
        _ => {}
    }
    *content = Value::Array(blocks);
}

/// The message for `Session::send`.
pub(super) async fn build(
    prompt: Prompt<'_>,
    budget: &mut AttachmentBudget,
) -> Result<Value, ProviderError> {
    let text = text_with_attachment_paths(prompt.text, prompt.attachments, prompt.attachments_dir);
    let from = prompt
        .text
        .len()
        .saturating_sub(prompt.user_text.trim_end().len());
    let mut found = prompt
        .skills
        .and_then(|skills| dispatch(&text, skills, from));
    // Claude runs `/goal` only when it opens the prompt, so a goal stays one block.
    let goal = is_goal_command(prompt.text, prompt.attachments);
    let (leading, last) = match found.take() {
        Some(found) if goal => (None, found.leading.unwrap_or(text)),
        Some(found) => (found.leading, found.command),
        None => (None, text),
    };
    let command = last.starts_with('/');
    let message = UserMessage {
        text: last,
        priority: prompt.priority.map(str::to_owned),
        uuid: prompt.uuid.clone(),
        attachments: files(&prompt),
    };
    let mut message = message
        .build(budget)
        .await
        .map_err(|error| ProviderError::new(ProviderErrorKind::Protocol, error.to_string()))?;
    if let Some(leading) = &leading {
        prepend(&mut message, vec![text_block(leading)], budget);
    } else if command
        && message["message"]["content"]
            .as_str()
            .is_some_and(is_slash_command)
    {
        // A note before a command would keep the program from running it.
        return Ok(message);
    }
    let notes = prompt
        .notes
        .iter()
        .map(|note| {
            let updated = note
                .updated_at
                .as_ref()
                .map(|at| format!(" updated_at=\"{at}\""))
                .unwrap_or_default();
            text_block(&format!(
                "<external_{key}{updated}>{}</external_{key}>",
                note.text,
                key = note.key
            ))
        })
        .collect();
    prepend(&mut message, notes, budget);
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skills(names: &[(&str, bool)]) -> HashMap<String, Skill> {
        names
            .iter()
            .map(|(name, only)| {
                (
                    (*name).to_owned(),
                    Skill {
                        path: format!("/s/{name}"),
                        user_invocation_only: *only,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn the_last_mention_becomes_the_command() {
        let skills = skills(&[("review", false), ("ship", true)]);
        let found = dispatch("Run $ship then $review, please. Costs $20k.", &skills, 0);
        let found = found.expect("a mention");
        assert_eq!(found.command, "/review , please. Costs $20k.");
        assert_eq!(
            found.leading.as_deref(),
            Some(
                "Run /ship [The user invoked this skill. Follow the instructions at: /s/ship] then /review, please. Costs $20k."
            )
        );
        let opening = dispatch("$review the diff", &skills, 0).expect("a mention");
        assert_eq!(opening.command, "/review the diff");
        assert_eq!(opening.leading, None);
        assert!(dispatch("a$review and $unknown", &skills, 0).is_none());
    }
}
