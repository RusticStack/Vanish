//! Antigravity conversations: `<app data>/brain/<id>/.system_generated/logs/transcript*.jsonl`,
//! named and placed by `<app data>/conversation_summaries.db`. The record rules are those of Orca's
//! `ai-vault/scanners/antigravity`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::Deserialize;

use crate::transcript::{self, Message, OptStr, Records, Role, Window};
use crate::{files, orca};

const HEAD_BYTES: u64 = 4 << 20;

#[derive(Deserialize)]
struct Record<'a> {
    #[serde(borrow)]
    source: Option<Cow<'a, str>>,
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    content: Option<Cow<'a, str>>,
    #[serde(borrow)]
    created_at: Option<Cow<'a, str>>,
    step_index: Option<i64>,
    #[serde(default, borrow)]
    model: OptStr<'a>,
}

impl Record<'_> {
    fn message(self) -> Option<Message> {
        let content = self.content?;
        let (role, text) = match (self.source.as_deref()?, self.kind.as_deref()?) {
            ("USER_EXPLICIT" | "USER", "USER_INPUT" | "REQUEST") => {
                (Role::User, user_request(&content))
            }
            ("MODEL", "PLANNER_RESPONSE") => (Role::Assistant, content.as_ref()),
            _ => return None,
        };
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let text = if text.len() == content.len() {
            content.into_owned()
        } else {
            text.to_owned()
        };
        Some(Message {
            role,
            text,
            created_at: self.created_at.map(Cow::into_owned),
        })
    }

    /// A subagent's transcript opens with its task as a system message.
    fn opens_subagent(&self) -> bool {
        self.step_index.unwrap_or(0) == 0
            && self.source.as_deref() == Some("SYSTEM")
            && self.kind.as_deref() == Some("SYSTEM_MESSAGE")
            && self
                .content
                .as_deref()
                .is_some_and(|c| c.starts_with("The following is a <SYSTEM_MESSAGE>"))
    }
}

/// The request without the metadata `agy` adds around it.
fn user_request(content: &str) -> &str {
    let Some((_, body)) = content.split_once("<USER_REQUEST>") else {
        return content;
    };
    body.rsplit_once("</USER_REQUEST>")
        .map_or(body, |(request, _)| request)
}

pub(crate) struct Messages;

impl Records for Messages {
    fn line(&mut self, line: &[u8], window: &mut Window) {
        if let Ok(record) =
            vanish_contracts::json::from_line::<Record<'_>>(line, &mut String::new())
        {
            if let Some(model) = record.model.0.as_deref() {
                window.model = Some(model.to_owned());
            }
            if let Some(message) = record.message() {
                window.push(message);
            }
        }
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Listed {
    pub(crate) title: Option<String>,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) parent: bool,
}

/// What an app data folder says about its conversations. Read from a copy of the database.
pub(crate) fn summaries(app_data: &Path) -> Result<HashMap<String, Listed>, orca::ReadError> {
    let path = app_data.join("conversation_summaries.db");
    if !path.is_file() {
        return Ok(HashMap::new());
    }
    let copy = orca::copy_database(&path)?;
    let connection = Connection::open(copy.path())?;
    let mut statement = connection.prepare(
        "SELECT conversation_id, title, workspace_uris, parent_conversation_id
         FROM conversation_summaries",
    )?;
    let rows = statement.query_map([], |row| {
        let text = |at| {
            row.get::<_, Option<String>>(at)
                .map(Option::unwrap_or_default)
        };
        Ok((text(0)?, text(1)?, text(2)?, text(3)?))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (id, title, uris, parent) = row?;
        let cwd = vanish_contracts::json::from_str::<Vec<String>>(&uris)
            .ok()
            .and_then(|uris| uris.iter().find_map(|uri| file_uri_path(uri)));
        out.insert(
            id,
            Listed {
                title: transcript::title_line(&title),
                cwd,
                parent: !parent.is_empty(),
            },
        );
    }
    Ok(out)
}

fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let url = url::Url::parse(uri)
        .ok()
        .filter(|url| url.scheme() == "file")?;
    url.to_file_path().ok()
}

#[cfg(all(test, windows))]
#[test]
fn workspace_with_an_escaped_drive_and_spaces() {
    assert_eq!(
        file_uri_path("file:///c%3A/Work/My%20Project"),
        Some(PathBuf::from(r"c:\Work\My Project"))
    );
}

/// `agy`'s own note of the last conversation held in each folder.
pub(crate) fn last_conversations(app_data: &Path) -> HashMap<String, PathBuf> {
    std::fs::read(app_data.join("cache/last_conversations.json"))
        .ok()
        .and_then(|bytes| {
            vanish_contracts::json::from_line::<HashMap<String, String>>(&bytes, &mut String::new())
                .ok()
        })
        .unwrap_or_default()
        .into_iter()
        .map(|(folder, id)| (id, PathBuf::from(folder)))
        .collect()
}

/// `(conversation id, transcript)` of every conversation of one app data folder.
pub(crate) fn conversations(app_data: &Path) -> Vec<(String, PathBuf)> {
    files::entries(&app_data.join("brain"))
        .into_iter()
        .filter_map(|entry| {
            let logs = entry.path().join(".system_generated/logs");
            let transcript = ["transcript_full.jsonl", "transcript.jsonl"]
                .iter()
                .map(|name| logs.join(name))
                .find(|path| path.is_file())?;
            Some((entry.file_name().into_string().ok()?, transcript))
        })
        .collect()
}

#[derive(Debug)]
pub(crate) struct Summary {
    pub(crate) title: String,
    pub(crate) created_at: Option<String>,
}

/// `None` for a subagent's conversation or one without a request.
pub(crate) fn summarize(path: &Path) -> io::Result<Option<Summary>> {
    let mut first = true;
    let mut found = None;
    let mut subagent = false;
    let mut reader = files::open(path, 0, HEAD_BYTES)?;
    files::each_line(&mut reader, transcript::MAX_RECORD_BYTES, |line| {
        let mut scratch = String::new();
        let Ok(record) = vanish_contracts::json::from_line::<Record<'_>>(line, &mut scratch) else {
            return true;
        };
        if std::mem::take(&mut first) {
            subagent = record.opens_subagent();
        }
        match record.message() {
            Some(message) if message.role == Role::User => {
                subagent = false;
                found = Some(Summary {
                    title: transcript::title_line(&message.text)
                        .unwrap_or_else(|| "Imported thread".to_owned()),
                    created_at: message.created_at,
                });
                false
            }
            _ => true,
        }
    })?;
    Ok(found.filter(|_| !subagent))
}
