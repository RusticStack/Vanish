//! The effect `thread-title.generate`: collect what a title is made from, ask the provider's
//! program once, and report the outcome. The run itself is the host's; it is the one model call of
//! this effect.

use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation as _;
use vanish_contracts::{
    ChatAttachment, CommandId, OrchestrationV2AppThread, OrchestrationV2AppThreadForkedFrom,
    OrchestrationV2ConversationMessage, ThreadId,
};
use vanish_db::rusqlite::Connection;

use super::delivery::wire;
use super::{Effects, Failure, TitleForkSource, TitleRequest};
use crate::decide::citations::to_plain_text;
use crate::model::{Effect, Error, TitleKind};
use crate::store::reads;

/// Bounds all attempts of a first title; a program otherwise waits minutes each.
const INITIAL_TIMEOUT: Duration = Duration::from_secs(45);
const INITIAL_RETRIES: u32 = 2;
const FIRST_RETRY_DELAY: Duration = Duration::from_secs(2);
const MAX_FAILURE_CHARS: usize = 300;
const GENERIC_FAILURE: &str = "Title generation failed.";
const ATTACHMENT_ONLY_PROMPT: &str = "[User attached one or more files without additional text. Respond using the conversation context and the attached files.]";

const MAX_CONTEXT: usize = 8_000;
const MAX_MESSAGE: usize = 2_000;
const MIN_LATER_USER_MESSAGE: usize = 160;
const OMITTED: &str = "[Earlier content truncated]\n\n";
const TRUNCATED: &str = "\n[Content truncated]\n";

/// An auth, permission or quota refusal fails the same way on every attempt.
static REFUSAL: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:40[13]|forbidden|unauthori[sz]ed|quota|usage limit)\b").ok()
});

#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Renamed(String),
    Unchanged,
    Failed(String),
}

/// What the request still needs: a newer request has nothing to report.
enum Prepared {
    Stale,
    Ended(Outcome),
    Ask(Box<TitleRequest>),
}

impl Effects {
    pub(super) async fn generate_title(
        &self,
        effect: &Effect,
        kind: &TitleKind,
    ) -> Result<(), Failure> {
        let request_id = &effect.command_id;
        let outcome = match self
            .prepare_title(&effect.thread_id, kind, request_id)
            .await
        {
            Ok(Prepared::Stale) => return Ok(()),
            Ok(Prepared::Ended(outcome)) => outcome,
            Ok(Prepared::Ask(_))
                if matches!(kind, TitleKind::Initial { .. })
                    && self.inner.host.background_busy().await =>
            {
                Outcome::Unchanged
            }
            Ok(Prepared::Ask(request)) => self.ask_title(&request, kind).await,
            Err(error) => {
                tracing::warn!(thread_id = %effect.thread_id, %error, "Thread title generation failed");
                Outcome::Failed(GENERIC_FAILURE.to_owned())
            }
        };
        let regenerate = *kind == TitleKind::Regenerate;
        let mut command = json!({
            "type": "thread.title.regeneration.complete",
            "commandId": format!("{request_id}:title-complete"),
            "threadId": effect.thread_id,
            "requestId": request_id,
        });
        if let Outcome::Renamed(title) = &outcome {
            command["title"] = Value::from(title.clone());
        }
        if regenerate {
            command["outcome"] = match &outcome {
                Outcome::Renamed(_) => json!({ "status": "renamed" }),
                Outcome::Unchanged => json!({ "status": "unchanged" }),
                Outcome::Failed(message) => json!({ "status": "failed", "message": message }),
            };
        }
        Ok(self.dispatch(command).await?)
    }

    async fn ask_title(&self, request: &TitleRequest, kind: &TitleKind) -> Outcome {
        let initial = matches!(kind, TitleKind::Initial { .. });
        let attempts = async {
            let mut delay = FIRST_RETRY_DELAY;
            let mut retries = if initial { INITIAL_RETRIES } else { 0 };
            loop {
                match self.inner.host.generate_title(request).await {
                    Ok(title) => return Ok(title),
                    Err(detail) => {
                        let refused = REFUSAL
                            .as_ref()
                            .is_some_and(|refusal| refusal.is_match(&detail));
                        if retries == 0 || refused {
                            return Err(detail);
                        }
                        retries -= 1;
                        tokio::time::sleep(delay).await;
                        delay *= 2;
                    }
                }
            }
        };
        let result = if initial {
            tokio::time::timeout(INITIAL_TIMEOUT, attempts)
                .await
                .unwrap_or_else(|_| Err("Timed out after 45 seconds.".to_owned()))
        } else {
            attempts.await
        };
        match result {
            Ok(title) => {
                let trimmed = title.trim();
                let same = !initial
                    && request
                        .previous_title
                        .as_deref()
                        .is_some_and(|previous| previous.trim() == trimmed);
                if trimmed == "New thread" || same {
                    Outcome::Unchanged
                } else {
                    Outcome::Renamed(title)
                }
            }
            Err(detail) => {
                tracing::warn!(thread_id = %request.thread_id, detail, "Thread title generation failed");
                Outcome::Failed(failure_message(&detail))
            }
        }
    }

    async fn prepare_title(
        &self,
        thread_id: &ThreadId,
        kind: &TitleKind,
        request_id: &CommandId,
    ) -> Result<Prepared, Error> {
        let (thread_id, kind, request_id) = (thread_id.clone(), kind.clone(), request_id.clone());
        self.inner
            .env
            .store
            .read(move |conn| prepare(conn, &thread_id, &kind, &request_id))
            .await
    }
}

fn prepare(
    conn: &Connection,
    thread_id: &ThreadId,
    kind: &TitleKind,
    request_id: &CommandId,
) -> Result<Prepared, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Err(Error::ThreadNotFound {
            thread_id: thread_id.clone(),
        });
    };
    let current = thread
        .title_regeneration
        .as_ref()
        .and_then(Option::as_ref)
        .is_some_and(|regeneration| &regeneration.request_id == request_id);
    if !current {
        return Ok(Prepared::Stale);
    }
    let Some(project) = reads::project(conn, &thread.project_id)? else {
        return Ok(Prepared::Ended(Outcome::Failed(
            "This thread's project no longer exists.".to_owned(),
        )));
    };
    let (message, attachments) = match kind {
        TitleKind::Initial { message_id } => reads::message(conn, message_id)?
            .filter(|message| !message.streaming)
            .map(|message| {
                let text = if attachment_only(&message.text) {
                    String::new()
                } else {
                    message.text
                };
                (text, message.attachments)
            })
            .unwrap_or_default(),
        TitleKind::Regenerate => {
            let messages: Vec<_> = reads::messages(conn, thread_id)?
                .into_iter()
                .filter(|message| !message.streaming)
                .collect();
            format_context(&messages)
        }
    };
    let fork_source = fork_source(conn, &thread)?;
    if message.is_empty() && attachments.is_empty() && fork_source.is_none() {
        return Ok(Prepared::Ended(Outcome::Failed(
            "This thread has no messages to title yet.".to_owned(),
        )));
    }
    // Storage cleanup removes worktrees but keeps the path; a program cannot start there.
    let cwd = thread
        .worktree_path
        .as_ref()
        .filter(|path| std::path::Path::new(path).exists())
        .unwrap_or(&project.workspace_root)
        .clone();
    Ok(Prepared::Ask(Box::new(TitleRequest {
        thread_id: thread.id.clone(),
        project_id: thread.project_id.clone(),
        project_title: project.title,
        cwd,
        message,
        attachments,
        model_selection: thread.model_selection.clone(),
        previous_title: (*kind == TitleKind::Regenerate).then(|| thread.title.clone()),
        fork_source,
    })))
}

/// A fork starts with no messages of its own, so its subject lives in the history it
/// inherited. A deleted source costs the fork that history, not its title.
fn fork_source(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
) -> Result<Option<TitleForkSource>, Error> {
    let mut title = None;
    let mut history = Vec::new();
    let mut seen = HashSet::from([thread.id.clone()]);
    let mut current = thread.clone();
    while let Some(OrchestrationV2AppThreadForkedFrom::Run(forked)) = &current.forked_from {
        if current.lineage.side_chat == Some(true) || !seen.insert(forked.thread_id.clone()) {
            break;
        }
        let Some(source) = reads::thread(conn, &forked.thread_id)? else {
            return Ok(None);
        };
        // Runs rolled back before the fork was made are not part of it.
        let ordinals: std::collections::HashMap<_, _> = reads::runs(conn, &forked.thread_id)?
            .into_iter()
            .filter(|run| {
                wire(&run.status) != "rolled_back"
                    || run.completed_at.is_none_or(|at| at >= current.created_at)
            })
            .map(|run| (run.id, run.ordinal))
            .collect();
        let Some(&fork_ordinal) = ordinals.get(&forked.run_id) else {
            break;
        };
        let imported = source
            .history_origin
            .as_ref()
            .is_some_and(|origin| wire(origin) == "v1_import");
        let messages: Vec<_> = reads::messages(conn, &forked.thread_id)?
            .into_iter()
            .filter(|message| {
                !message.streaming
                    && message.run_id.as_ref().map_or(imported, |id| {
                        ordinals
                            .get(id)
                            .is_some_and(|ordinal| *ordinal <= fork_ordinal)
                    })
            })
            .collect();
        history.push(messages);
        title.get_or_insert_with(|| source.title.clone());
        current = source;
    }
    let messages: Vec<_> = history.into_iter().rev().flatten().collect();
    let (context, _) = format_context(&messages);
    Ok(title
        .filter(|_| !context.is_empty())
        .map(|title| TitleForkSource {
            title,
            history: context,
        }))
}

fn attachment_only(text: &str) -> bool {
    let rest = text
        .get(..11)
        .filter(|start| start.eq_ignore_ascii_case("ultrathink:"))
        .map_or(text, |start| text[start.len()..].trim_start());
    rest == ATTACHMENT_ONLY_PROMPT
}

/// The last line of what the program said, shortened.
fn failure_message(detail: &str) -> String {
    let output = detail.trim_end();
    if output.is_empty() {
        return GENERIC_FAILURE.to_owned();
    }
    let line = output.rsplit('\n').next().unwrap_or(output).trim_start();
    if units(line) <= MAX_FAILURE_CHARS {
        return line.to_owned();
    }
    let mut kept = String::new();
    let mut length = 0;
    for grapheme in line.graphemes(true) {
        length += units(grapheme);
        if length > MAX_FAILURE_CHARS - 1 {
            break;
        }
        kept.push_str(grapheme);
    }
    format!("{kept}…")
}

/// Length in UTF-16 units.
fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The first `limit` units, never half a character.
fn head(text: &str, limit: usize) -> &str {
    let mut used = 0;
    let end = text
        .char_indices()
        .find(|(_, c)| {
            used += c.len_utf16();
            used > limit
        })
        .map_or(text.len(), |(index, _)| index);
    &text[..end]
}

/// The last `limit` units, never half a character.
fn tail(text: &str, limit: usize) -> &str {
    let mut used = 0;
    let start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| {
            used += c.len_utf16();
            used <= limit
        })
        .last()
        .map_or(text.len(), |(index, _)| index);
    &text[start..]
}

fn limit_message(text: &str, budget: usize) -> String {
    if units(text) <= budget {
        return text.to_owned();
    }
    if budget <= units(TRUNCATED) {
        return String::new();
    }
    let available = budget - units(TRUNCATED);
    let front = available.div_ceil(2);
    format!(
        "{}{TRUNCATED}{}",
        head(text, front),
        tail(text, available - front)
    )
}

struct Section<'a> {
    user: bool,
    prefix: &'static str,
    contents: String,
    attachments: &'a [ChatAttachment],
}

/// Which parts of a conversation go into the title prompt, and how long.
fn format_context(
    messages: &[OrchestrationV2ConversationMessage],
) -> (String, Vec<ChatAttachment>) {
    let sections: Vec<Section<'_>> = messages
        .iter()
        .filter_map(|message| {
            let text = if attachment_only(&message.text) {
                ""
            } else {
                message.text.as_str()
            };
            let role = wire(&message.role);
            let compaction = role == "user"
                && text.trim().eq_ignore_ascii_case("/compact")
                && message.attachments.is_empty();
            let notice = role == "user"
                && wire(&message.created_by) == "agent"
                && wire(&message.creation_source) == "server";
            // Thinking traces dwarf answers without identifying the subject.
            if role == "system"
                || role == "reasoning"
                || compaction
                || notice
                || (text.trim().is_empty() && message.attachments.is_empty())
            {
                return None;
            }
            let names = message
                .attachments
                .iter()
                .filter_map(|attachment| {
                    serde_json::to_value(attachment)
                        .ok()?
                        .get("name")?
                        .as_str()
                        .map(str::to_owned)
                })
                .collect::<Vec<_>>()
                .join(", ");
            let text = to_plain_text(text);
            let mut contents = text.trim().to_owned();
            if !names.is_empty() {
                if !contents.is_empty() {
                    contents.push('\n');
                }
                contents.push_str(&format!("[Attachments: {names}]"));
            }
            let user = role == "user";
            Some(Section {
                user,
                prefix: if user { "USER:\n" } else { "ASSISTANT:\n" },
                contents,
                attachments: &message.attachments,
            })
        })
        .collect();
    let mut selected: Vec<Option<String>> = vec![None; sections.len()];
    let mut remaining = MAX_CONTEXT - units(OMITTED);
    let add =
        |index: usize, budget: usize, selected: &mut Vec<Option<String>>, remaining: &mut usize| {
            if selected[index].is_some() {
                return;
            }
            let section = &sections[index];
            let limit = budget
                .min(*remaining)
                .saturating_sub(units(section.prefix) + 2);
            if limit <= units(TRUNCATED) {
                return;
            }
            let contents = limit_message(&section.contents, limit);
            if contents.is_empty() {
                return;
            }
            let text = format!("{}{contents}", section.prefix);
            *remaining -= units(&text) + 2;
            selected[index] = Some(text);
        };
    let first_user = sections.iter().position(|section| section.user);
    if let Some(index) = first_user {
        add(index, MAX_MESSAGE, &mut selected, &mut remaining);
    }
    let later: Vec<usize> = (0..sections.len())
        .filter(|&index| sections[index].user && Some(index) != first_user)
        .collect();
    // An even share, so that a long run of detailed requests keeps its oldest ones.
    let share = MIN_LATER_USER_MESSAGE.max(remaining.saturating_sub(2_000) / later.len().max(1));
    for &index in later.iter().rev() {
        let budget = MAX_MESSAGE.min(share).min(remaining.saturating_sub(2_000));
        add(index, budget, &mut selected, &mut remaining);
    }
    for index in (0..sections.len()).rev() {
        if !sections[index].user {
            add(index, MAX_MESSAGE, &mut selected, &mut remaining);
        }
    }
    for user in [true, false] {
        for index in (0..sections.len()).rev() {
            let section = &sections[index];
            let Some(previous) = selected[index].as_ref().filter(|_| section.user == user) else {
                continue;
            };
            let budget = (units(previous) + remaining).saturating_sub(units(section.prefix));
            let expanded = format!(
                "{}{}",
                section.prefix,
                limit_message(&section.contents, budget)
            );
            remaining = (remaining + units(previous)).saturating_sub(units(&expanded));
            selected[index] = Some(expanded);
        }
    }
    let retained: Vec<usize> = (0..sections.len())
        .filter(|&index| selected[index].is_some())
        .collect();
    let truncated = retained.iter().any(|&index| {
        selected[index].as_deref()
            != Some(format!("{}{}", sections[index].prefix, sections[index].contents).as_str())
    });
    let body = retained
        .iter()
        .filter_map(|&index| selected[index].as_deref())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mark = if truncated || retained.len() < sections.len() {
        OMITTED
    } else {
        ""
    };
    let first = first_user.and_then(|index| sections[index].attachments.first());
    let recent: Vec<&ChatAttachment> = retained
        .iter()
        .flat_map(|&index| sections[index].attachments)
        .filter(|attachment| Some(*attachment) != first)
        .collect();
    let keep = if first.is_some() { 3 } else { 4 };
    let attachments = first
        .into_iter()
        .chain(
            recent
                .iter()
                .copied()
                .skip(recent.len().saturating_sub(keep)),
        )
        .cloned()
        .collect();
    (format!("{mark}{body}"), attachments)
}
