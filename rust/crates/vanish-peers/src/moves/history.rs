//! The conversation that goes along, and what the chat's subagents left.

use std::path::PathBuf;

use vanish_assets::Assets;
use vanish_contracts::{ChatAttachment, DateTimeUtc, ThreadId};
use vanish_core::model::Error;
use vanish_core::store::moved::{
    ConversationLimits, MovedMessage, SubagentWork, conversation, cut,
};
use vanish_db::rusqlite::Connection;
use vanish_git::moves::{MOVED_BRANCH_PREFIX, PackedExtra};

use super::MAX_ATTACHMENTS;

const MAX_MESSAGES: usize = 2_000;
const MAX_TEXT: usize = 200_000;
const MAX_BYTES: usize = 4 * 1024 * 1024;

pub(super) const MAX_SUBAGENTS: usize = 500;
const MAX_REPORT: usize = 8_000;
const MAX_REPORTS: usize = 150_000;
const MAX_LISTING: usize = 190_000;

/// A file of a message that goes along.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Carried {
    pub(super) id: String,
    pub(super) path: PathBuf,
    pub(super) size: u64,
}

#[derive(Debug, Default)]
pub(super) struct Conversation {
    /// Oldest first.
    pub(super) messages: Vec<MovedMessage>,
    pub(super) attachments: Vec<Carried>,
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn json_size(value: &impl serde::Serialize) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX / 4, |text| text.len() + 1)
}

fn name_of(attachment: &ChatAttachment) -> (&str, &str) {
    match attachment {
        ChatAttachment::Image(image) => (&image.id, &image.name),
        ChatAttachment::File(file) => (&file.id, &file.name),
        ChatAttachment::Unknown(other) => (&other.id, &other.name),
    }
}

/// Picks the files that fit, newest first.
struct Files<'a> {
    assets: &'a Assets,
    left: u64,
    carried: Vec<Carried>,
    behind: Vec<String>,
}

impl Files<'_> {
    fn take(&mut self, attachment: &ChatAttachment) -> bool {
        let (id, name) = name_of(attachment);
        if self.carried.iter().any(|carried| carried.id == id) {
            return true;
        }
        let stored = self.assets.attachment_path(id).map(PathBuf::from);
        let size = stored
            .as_ref()
            .and_then(|path| std::fs::metadata(path).ok());
        let (Some(path), Some(size)) = (stored, size.map(|found| found.len())) else {
            self.behind.push(name.to_owned());
            return false;
        };
        if size > self.left || matches!(attachment, ChatAttachment::Unknown(_)) {
            self.behind.push(name.to_owned());
            return false;
        }
        self.left -= size;
        self.carried.push(Carried {
            id: id.to_owned(),
            path,
            size,
        });
        true
    }
}

/// The newest messages that fit, with `reports` put in before the last exchange: whoever has to
/// shorten the history drops its beginning.
pub(super) fn conversation_with(
    conn: &Connection,
    assets: &Assets,
    thread_id: &ThreadId,
    reports: Vec<String>,
    now: DateTimeUtc,
) -> Result<Conversation, Error> {
    let report = |text: String, at: DateTimeUtc| MovedMessage {
        from_user: false,
        text,
        created_at: at,
        attachments: Vec::new(),
    };
    let mut bytes: usize = reports
        .iter()
        .map(|text| json_size(&report(text.clone(), now)))
        .sum();
    let mut files = Files {
        assets,
        left: MAX_ATTACHMENTS,
        carried: Vec::new(),
        behind: Vec::new(),
    };
    let mut newest_first: Vec<MovedMessage> = Vec::new();
    let limits = ConversationLimits {
        messages: MAX_MESSAGES,
        text: MAX_TEXT,
    };
    let room = MAX_MESSAGES.saturating_sub(reports.len() + 1);
    conversation(conn, thread_id, limits, |mut message| {
        bytes += json_size(&message);
        if bytes > MAX_BYTES || newest_first.len() == room {
            return false;
        }
        message
            .attachments
            .retain(|attachment| files.take(attachment));
        newest_first.push(message);
        true
    })?;

    let mut reports = reports;
    if !files.behind.is_empty() {
        let names = files.behind.join(", ");
        reports.insert(
            0,
            format!(
                "Files attached to earlier messages stayed on the source machine: {}.",
                cut(&names, 4_000)
            ),
        );
    }
    if !reports.is_empty() {
        let last = |from_user| newest_first.iter().position(|m| m.from_user == from_user);
        let at = last(true).max(last(false)).map_or(0, |index| index + 1);
        // Between its neighbours in time too, for whoever sorts by that.
        let when = at.checked_sub(1).and_then(|index| newest_first.get(index));
        let when = when.map_or(now, |message| message.created_at);
        newest_first.splice(at..at, reports.into_iter().map(|text| report(text, when)));
    }
    newest_first.reverse();
    Ok(Conversation {
        messages: newest_first,
        attachments: files.carried,
    })
}

/// The branch a subagent's work becomes there, distinct for each move and each checkout.
pub(super) fn moved_branch(move_id: &str, index: usize, from: Option<&str>) -> String {
    let mut slug = String::new();
    for c in from.unwrap_or_default().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_matches('-').chars().take(80).collect();
    let slug = if slug.is_empty() { "subagent" } else { &slug };
    format!(
        "{MOVED_BRANCH_PREFIX}{}/{}-{slug}",
        cut(move_id, 8),
        index + 1
    )
}

fn checkout_report(work: &PackedExtra) -> Option<String> {
    if let Some(commit) = &work.pushed_commit {
        return Some(format!("Its work is on the remote at commit {commit}."));
    }
    if let Some(reason) = &work.left {
        return Some(format!(
            "The work in its own checkout stayed on that machine. {reason}"
        ));
    }
    work.commit.as_ref()?;
    let place = format!(
        "The work from its own checkout is here as the branch {}",
        work.branch
    );
    Some(if work.separate_index {
        format!(
            "{place}. Its last commit holds the working tree and its parent holds the staged version."
        )
    } else if work.uncommitted {
        format!("{place}, whose last commit holds what was uncommitted when the thread moved.")
    } else {
        format!("{place}.")
    })
}

/// Joins the sections to messages of about 12,000 bytes, so that a history that is cut loses some
/// of them and not all.
fn joined(summary: String, sections: Vec<String>) -> Vec<String> {
    let mut size = json_size(&summary);
    let mut messages = vec![summary];
    for section in sections {
        let more = json_size(&section) + 4;
        match messages.last_mut() {
            Some(last) if size + more <= 12_000 => {
                last.push_str("\n\n");
                last.push_str(&section);
                size += more;
            }
            _ => {
                messages.push(section);
                size = more;
            }
        }
    }
    messages
}

fn filled(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the subagents were asked and said last, and where the work of their own checkouts is now.
/// They stay where they ran, and the agent there cannot ask for them. `listed` is newest first.
pub(super) fn subagent_reports(
    listed: &[SubagentWork],
    mut unlisted: usize,
    extras: &[PackedExtra],
) -> Vec<String> {
    if listed.is_empty() && extras.is_empty() {
        return Vec::new();
    }
    let mut written = 0;
    let mut listing = 0;
    let mut sections = Vec::new();
    for SubagentWork { task, chat, last } in listed {
        let worktree = chat.as_ref().and_then(|chat| chat.worktree_path.as_deref());
        let work = worktree.and_then(|worktree| {
            let is_its = |extra: &&PackedExtra| {
                extra
                    .cwd
                    .as_ref()
                    .is_some_and(|cwd| cwd.as_os_str() == worktree)
            };
            extras.iter().find(is_its)
        });
        let title = task
            .title
            .as_deref()
            .or(chat.as_ref().map(|chat| chat.title.as_str()));
        let heading = format!(
            "{} ({})",
            cut(title.unwrap_or("Subagent"), 200),
            task.status
        );
        let place = work.and_then(checkout_report);
        let asked = task.prompt.trim();
        let said = filled(task.result.as_deref())
            .or(filled(last.as_deref()))
            .or(filled(task.progress.as_deref()))
            .unwrap_or("It reported nothing.");
        // The newest in full; when there are too many, the older ones keep one line.
        let section = if written < MAX_REPORTS {
            let mut parts = vec![
                format!("## {heading}"),
                format!("Task: {}", cut(asked, 2_000)),
            ];
            parts.extend(place);
            parts.push(cut(said, MAX_REPORT).to_owned());
            parts.join("\n\n")
        } else {
            let place = place.unwrap_or_default();
            let (asked, said) = (cut(asked, 100), cut(said, 160));
            one_line(&format!("- {heading} Task: {asked} Report: {said} {place}"))
        };
        let size = units(&section);
        if listing + size > MAX_LISTING {
            unlisted += 1;
            continue;
        }
        written += size;
        listing += size + 2;
        sections.push(section);
    }

    let branches: Vec<String> = extras
        .iter()
        .filter(|extra| extra.commit.is_some())
        .map(|extra| {
            let lfs = if extra.lfs { " (Git LFS pointers)" } else { "" };
            format!("{}{lfs}", extra.branch)
        })
        .collect();
    let missing: Vec<String> = extras
        .iter()
        .filter(|extra| extra.cwd.is_none())
        .filter_map(|extra| {
            let reason = extra.left.as_ref()?;
            Some(format!("{} stayed behind. {reason}", extra.branch))
        })
        .collect();
    let names = branches.join(", ");
    let many = units(&names) > 4_000;
    let mut summary = vec![
        "Subagents this thread started before it moved stayed on the source machine. Their reports are in the imported conversation.".to_owned(),
    ];
    if many {
        summary.push(format!(
            "This move carried {} branches. List them with git branch --list '{MOVED_BRANCH_PREFIX}*'.",
            branches.len()
        ));
    } else if !names.is_empty() {
        summary.push(format!("Branches carried by this move: {names}."));
    }
    if !missing.is_empty() {
        summary.push(format!(
            "{} previously carried branches did not move this time.",
            missing.len()
        ));
    }
    if unlisted > 0 {
        summary.push(format!("{unlisted} earlier subagents are not listed."));
    }
    sections.extend(missing);
    if many {
        sections.extend(branches.iter().map(|branch| format!("- {branch}")));
    }
    joined(summary.join("\n\n"), sections)
}

#[cfg(test)]
mod tests {
    use super::{joined, moved_branch};

    #[test]
    fn names_a_subagents_branch() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            moved_branch(id, 0, Some("feature/a  b")),
            "vanish/moved/01234567/1-feature-a-b"
        );
        assert_eq!(
            moved_branch(id, 1, Some("//")),
            "vanish/moved/01234567/2-subagent"
        );
        assert_eq!(
            moved_branch(id, 2, None),
            "vanish/moved/01234567/3-subagent"
        );
    }

    #[test]
    fn keeps_reports_in_pieces() {
        let sections = vec!["a".repeat(7_000), "b".repeat(7_000), "c".to_owned()];
        let messages = joined("s".to_owned(), sections);
        assert_eq!(messages.len(), 2);
        assert!(messages[0].starts_with("s\n\naaa"));
        assert!(messages[1].ends_with("b\n\nc"));
    }
}
