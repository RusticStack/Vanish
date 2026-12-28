//! The conversation that goes along, and what the chat's subagents left.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;
use vanish_contracts::{ChatAttachment, DateTimeUtc, ThreadId};
use vanish_core::model::Error;
use vanish_core::store::moved::{
    ConversationLimits, MovedMessage, SubagentWork, conversation, cut,
};
use vanish_db::rusqlite::Connection;
use vanish_git::moves::{MOVED_BRANCH_PREFIX, PackedExtra};

use super::scratch::{Found, attachment_contents};
use super::{MAX_ATTACHMENTS, MOVE_RESERVE, What};

const MAX_MESSAGES: usize = 2_000;
const MAX_TEXT: usize = 200_000;
const MAX_BYTES: usize = 4 * 1024 * 1024;

pub(super) const MAX_SUBAGENTS: usize = 500;
const MAX_REPORT: usize = 8_000;
const MAX_REPORTS: usize = 150_000;
const MAX_LISTING: usize = 190_000;

const CHANGED: &str = "An attachment changed during the move. Check the files and move again.";

#[derive(Debug)]
pub(super) struct Attachments {
    pub(super) files: Vec<Found>,
    digest: [u8; 32],
}

impl Attachments {
    pub(super) fn take(
        files: Vec<Found>,
        out: &Path,
        free: Option<u64>,
        cancel: &CancellationToken,
    ) -> Result<Self, String> {
        let required = files.iter().map(|file| file.size).sum::<u64>();
        let free =
            free.ok_or("Could not check the space available for attachments on this computer.")?;
        if free.saturating_sub(required) < MOVE_RESERVE {
            return Err(
                "Free up space on this computer to pack the attachments, then retry.".to_owned(),
            );
        }
        fs::create_dir(out).map_err(|_| "Could not store the attachments for the move.")?;
        let digest = attachment_contents(&files, Some(out), cancel)?;
        Ok(Self { files, digest })
    }

    pub(super) fn verify(&self, cancel: &CancellationToken) -> Result<(), String> {
        if attachment_contents(&self.files, None, cancel)? != self.digest {
            return Err(CHANGED.to_owned());
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(super) struct Conversation {
    /// Oldest first.
    pub(super) messages: Vec<MovedMessage>,
    pub(super) attachments: Vec<Found>,
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn json_size(value: &impl serde::Serialize) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX / 4, |text| text.len() + 1)
}

/// Keep sizes beside the messages. We only know how much room the subagent reports
/// take after the checkout has been packed and the database reader released.
#[derive(Debug, Default)]
pub(super) struct History(Vec<(MovedMessage, usize)>);

impl History {
    pub(super) fn read(conn: &Connection, thread_id: &ThreadId) -> Result<Self, Error> {
        let mut bytes = 0;
        let mut newest = Vec::new();
        let limits = ConversationLimits {
            messages: MAX_MESSAGES,
            text: MAX_TEXT,
        };
        conversation(conn, thread_id, limits, |message| {
            bytes += json_size(&message);
            if bytes > MAX_BYTES {
                return false;
            }
            newest.push((message, bytes));
            true
        })?;
        Ok(Self(newest))
    }
}

/// Keep the first decision for every id, including files that are missing or too large.
struct Files {
    left: u64,
    slots: usize,
    seen: HashMap<String, Option<u64>>,
    carried: Vec<Found>,
    behind: Vec<String>,
}

impl Files {
    fn take(
        &mut self,
        attachment: &ChatAttachment,
        find: &mut impl FnMut(&str) -> Option<PathBuf>,
    ) -> Result<bool, String> {
        let (id, name, size) = match attachment {
            ChatAttachment::Image(a) => (&a.id, &a.name, a.size_bytes),
            ChatAttachment::File(a) => (&a.id, &a.name, a.size_bytes),
            ChatAttachment::Unknown(a) => (&a.id, &a.name, a.size_bytes),
        };
        if let Some(previous) = self.seen.get(id) {
            if previous.is_some_and(|bytes| bytes != size) {
                return Err(CHANGED.to_owned());
            }
            return Ok(previous.is_some() && !matches!(attachment, ChatAttachment::Unknown(_)));
        }
        let stored = if size > self.left
            || self.carried.len() == self.slots
            || matches!(attachment, ChatAttachment::Unknown(_))
        {
            None
        } else {
            find(id).and_then(|path| {
                let info = fs::symlink_metadata(&path).ok()?;
                info.is_file().then_some((path, info))
            })
        };
        let Some((path, info)) = stored else {
            self.behind.push(name.clone());
            self.seen.insert(id.clone(), None);
            return Ok(false);
        };
        if info.len() != size {
            return Err(CHANGED.to_owned());
        }
        self.left -= size;
        self.seen.insert(id.clone(), Some(size));
        self.carried.push(Found {
            what: What::Attachment { id: id.clone() },
            path,
            size,
            modified: info.modified().ok(),
        });
        Ok(true)
    }
}

/// The newest messages that fit, with reports before the last exchange. This runs
/// on a blocking worker, outside the database snapshot.
pub(super) fn conversation_with(
    history: History,
    mut find: impl FnMut(&str) -> Option<PathBuf>,
    mut reports: Vec<String>,
    now: DateTimeUtc,
    slots: usize,
    cancel: &CancellationToken,
) -> Result<Conversation, String> {
    let report = |text: String, at: DateTimeUtc| MovedMessage {
        from_user: false,
        text,
        created_at: at,
        attachments: Vec::new(),
    };
    let bytes: usize = reports
        .iter()
        .map(|text| json_size(&report(text.clone(), now)))
        .sum();
    let mut files = Files {
        left: MAX_ATTACHMENTS,
        slots,
        seen: HashMap::new(),
        carried: Vec::new(),
        behind: Vec::new(),
    };
    let mut newest_first = Vec::new();
    let room = MAX_MESSAGES.saturating_sub(reports.len() + 1);
    for (mut message, cumulative) in history.0.into_iter().take(room) {
        if cumulative > MAX_BYTES.saturating_sub(bytes) {
            break;
        }
        for attachment in std::mem::take(&mut message.attachments) {
            if cancel.is_cancelled() {
                return Err("The move was cancelled.".to_owned());
            }
            if files.take(&attachment, &mut find)? {
                message.attachments.push(attachment);
            }
        }
        newest_first.push(message);
    }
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
    use super::*;
    use vanish_contracts::ChatFileAttachment;

    fn file(id: &str, size_bytes: u64) -> ChatAttachment {
        ChatAttachment::File(ChatFileAttachment {
            id: id.to_owned(),
            name: format!("{id}.txt"),
            mime_type: "text/plain".to_owned(),
            size_bytes,
            source: None,
        })
    }

    fn message(text: &str, attachments: Vec<ChatAttachment>) -> MovedMessage {
        MovedMessage {
            from_user: true,
            text: text.to_owned(),
            created_at: DateTimeUtc::default(),
            attachments,
        }
    }

    #[test]
    fn packs_each_id_once_and_rejects_late_replacements_and_deletions()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("new");
        let original = vec![b'a'; 1024 * 1024 + 3];
        fs::write(&path, &original)?;
        let modified = fs::metadata(&path)?.modified()?;
        fs::write(root.path().join("old"), "old")?;
        let new = file("new", original.len() as u64);
        let old = file("old", 3);
        let absent = file("missing", 3);
        let newest = message("newest", vec![new.clone(), absent.clone()]);
        let earlier = message(
            "earlier",
            vec![
                absent,
                file("too-large", MAX_ATTACHMENTS),
                old.clone(),
                new.clone(),
                file("no-slot", 1),
            ],
        );
        let history = History(vec![(newest, 100), (earlier, 200)]);
        let out = root.path().join("move files");
        let mut looked_up = Vec::new();
        let cancel = CancellationToken::new();
        let packed = conversation_with(
            history,
            |id| {
                looked_up.push(id.to_owned());
                Some(root.path().join(id))
            },
            Vec::new(),
            DateTimeUtc::default(),
            2,
            &cancel,
        )?;
        assert_eq!(looked_up, ["new", "missing", "old"]);
        assert_eq!(
            packed.messages[0],
            message("earlier", vec![old, new.clone()])
        );
        assert!(
            packed.messages[1]
                .text
                .contains("missing.txt, too-large.txt, no-slot.txt")
        );
        assert_eq!(packed.messages[2], message("newest", vec![new]));
        let minimum = MOVE_RESERVE + original.len() as u64 + 3;
        assert!(
            Attachments::take(packed.attachments.clone(), &out, Some(minimum - 1), &cancel)
                .is_err()
        );
        assert!(!out.exists());
        let checked = Attachments::take(packed.attachments, &out, Some(minimum), &cancel)?;
        assert_eq!(checked.files.len(), 2);
        checked.verify(&cancel)?;
        fs::write(&path, vec![b'b'; original.len()])?;
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(modified)?;
        assert!(checked.verify(&cancel).is_err());
        assert_eq!(fs::read(out.join("0"))?, original);
        assert_eq!(fs::read(out.join("1"))?, b"old");
        fs::remove_file(path)?;
        assert!(checked.verify(&cancel).is_err());
        Ok(())
    }

    #[test]
    fn conflicting_sizes_for_one_id_never_reach_the_manifest()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("file");
        fs::write(&path, "abc")?;
        let history = History(vec![
            (message("new", vec![file("id", 3)]), 100),
            (message("old", vec![file("id", 2)]), 200),
        ]);
        let packed = conversation_with(
            history,
            |_| Some(path.clone()),
            Vec::new(),
            DateTimeUtc::default(),
            1,
            &CancellationToken::new(),
        );
        assert!(matches!(packed, Err(reason) if reason == CHANGED));
        Ok(())
    }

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
