//! The only module that reads Claude Code's own transcript files. Their format is private and
//! may change with any release, so everything here gives up quietly on what it does not know.
//! It never reads any other file of an account folder.
//!
//! `<config>/projects/**/*.jsonl`, for usage history:
//! `type`, `timestamp`, `requestId`, `sessionId`, `costUSD`, `message.id`, `message.model`,
//! `message.usage.{input_tokens, cache_read_input_tokens, cache_creation_input_tokens,
//! output_tokens, output_tokens_details.thinking_tokens,
//! cache_creation.ephemeral_1h_input_tokens, speed, iterations[]}`; of an iteration `type`,
//! `model` and the same token fields.
//!
//! `<config>/projects/*/<session>/subagents/agent-<task>.jsonl`, for a subagent's effort:
//! `type`, `isMeta`, `isApiErrorMessage`, `effort`.
//!
//! Replaces `claudeUsage.ts` and the adapter's following of subagent transcripts.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;
use tokio::io::AsyncReadExt;

/// Claude Code uses this model for local placeholders that never reached the API.
const SYNTHETIC_MODEL: &str = "<synthetic>";
const MAX_LINE_BYTES: u64 = 16 * 1024 * 1024;
/// How far into a subagent's transcript its first reply is looked for.
const EFFORT_READ_BYTES: u64 = 512 * 1024;

/// What one API response used.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageRecord {
    /// Milliseconds since the Unix epoch.
    pub timestamp_ms: i64,
    pub model: String,
    pub session_id: String,
    pub uncached_input_tokens: u64,
    pub cached_input_tokens: u64,
    pub cache_creation_tokens: u64,
    /// The part of `cache_creation_tokens` kept for an hour.
    pub cache_creation_1h_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub reported_cost_usd: Option<f64>,
    pub fast: bool,
    /// Lines with the same key report the same response.
    pub dedupe_key: Option<String>,
}

impl UsageRecord {
    /// A response is written once per content block, and a subagent's blocks can carry usage
    /// from the start of the stream as well as the final one: the largest of each counts.
    fn absorb(&mut self, other: &Self) {
        for (mine, theirs) in [
            (&mut self.uncached_input_tokens, other.uncached_input_tokens),
            (&mut self.cached_input_tokens, other.cached_input_tokens),
            (&mut self.cache_creation_tokens, other.cache_creation_tokens),
            (
                &mut self.cache_creation_1h_tokens,
                other.cache_creation_1h_tokens,
            ),
            (&mut self.output_tokens, other.output_tokens),
            (&mut self.reasoning_tokens, other.reasoning_tokens),
        ] {
            *mine = (*mine).max(theirs);
        }
        self.reported_cost_usd = self.reported_cost_usd.or(other.reported_cost_usd);
    }
}

/// Days since 1970-01-01 of a date in the Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted = (month + 9) % 12;
    let day_of_year = (153 * shifted + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Milliseconds of an ISO 8601 time such as `2026-08-07T04:05:13.944Z`.
fn timestamp_ms(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let number = |from: usize, len: usize| -> Option<i64> {
        let part = bytes.get(from..from + len)?;
        part.iter().try_fold(0, |n, b| {
            b.is_ascii_digit().then(|| n * 10 + i64::from(b - b'0'))
        })
    };
    let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if separators
        .iter()
        .any(|&(at, want)| bytes.get(at) != Some(&want))
    {
        return None;
    }
    let (year, month, day) = (number(0, 4)?, number(5, 2)?, number(8, 2)?);
    let (hour, minute, second) = (number(11, 2)?, number(14, 2)?, number(17, 2)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    let mut at = 19;
    let mut millis = 0;
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        let mut scale = 100;
        while let Some(digit) = bytes.get(at).filter(|b| b.is_ascii_digit()) {
            millis += i64::from(digit - b'0') * scale;
            scale /= 10;
            at += 1;
        }
    }
    let offset = match bytes.get(at) {
        Some(b'Z') | None => 0,
        Some(&sign @ (b'+' | b'-')) => {
            let minutes = number(at + 1, 2)? * 60 + number(at + 4, 2)?;
            if sign == b'+' { minutes } else { -minutes }
        }
        Some(_) => return None,
    };
    let minutes = (days_from_civil(year, month, day) * 24 + hour) * 60 + minute - offset;
    Some((minutes * 60 + second) * 1000 + millis)
}

fn tokens(value: &Value) -> u64 {
    value
        .as_u64()
        .or_else(|| value.as_f64().filter(|n| *n > 0.0).map(|n| n as u64))
        .unwrap_or(0)
}

/// The token counts of `usage`, on a record that names everything else.
fn with_tokens(mut record: UsageRecord, usage: &Value) -> UsageRecord {
    record.uncached_input_tokens = tokens(&usage["input_tokens"]);
    record.cached_input_tokens = tokens(&usage["cache_read_input_tokens"]);
    record.cache_creation_tokens = tokens(&usage["cache_creation_input_tokens"]);
    record.cache_creation_1h_tokens = tokens(&usage["cache_creation"]["ephemeral_1h_input_tokens"]);
    record.output_tokens = tokens(&usage["output_tokens"]);
    record.reasoning_tokens =
        tokens(&usage["output_tokens_details"]["thinking_tokens"]).min(record.output_tokens);
    record
}

fn model_of(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|m| !m.is_empty() && *m != SYNTHETIC_MODEL)
}

/// The usage one transcript line reports: the response's own, and one per advisor call, which
/// runs on another model and appears only in `iterations`.
fn usage_of_line(line: &str, records: &mut Vec<UsageRecord>) {
    let Ok(entry) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let message = &entry["message"];
    let usage = &message["usage"];
    if entry["type"] != "assistant" || !usage.is_object() {
        return;
    }
    let Some(timestamp_ms) = entry["timestamp"].as_str().and_then(timestamp_ms) else {
        return;
    };
    let Some(model) = model_of(&message["model"]) else {
        return;
    };
    let (message_id, request_id) = (message["id"].as_str(), entry["requestId"].as_str());
    let dedupe_key = (message_id.is_some() || request_id.is_some()).then(|| {
        format!(
            "{}:{}",
            message_id.unwrap_or_default(),
            request_id.unwrap_or_default()
        )
    });
    let record = UsageRecord {
        timestamp_ms,
        model: model.to_owned(),
        session_id: entry["sessionId"].as_str().unwrap_or_default().to_owned(),
        uncached_input_tokens: 0,
        cached_input_tokens: 0,
        cache_creation_tokens: 0,
        cache_creation_1h_tokens: 0,
        output_tokens: 0,
        reasoning_tokens: 0,
        reported_cost_usd: entry["costUSD"].as_f64(),
        fast: usage["speed"] == "fast",
        dedupe_key,
    };
    let iterations = usage["iterations"].as_array().into_iter().flatten();
    for (index, iteration) in iterations.enumerate() {
        if iteration["type"] != "advisor_message" {
            continue;
        }
        let Some(model) = model_of(&iteration["model"]) else {
            continue;
        };
        let advisor = UsageRecord {
            model: model.to_owned(),
            reported_cost_usd: None,
            dedupe_key: record
                .dedupe_key
                .as_ref()
                .map(|key| format!("{key}:advisor:{index}")),
            ..record.clone()
        };
        records.push(with_tokens(advisor, iteration));
    }
    records.push(with_tokens(record, usage));
}

#[derive(Default)]
struct History {
    records: Vec<UsageRecord>,
    seen: HashMap<String, usize>,
}

impl History {
    fn add(&mut self, record: UsageRecord) {
        if let Some(key) = &record.dedupe_key {
            if let Some(&at) = self.seen.get(key) {
                self.records[at].absorb(&record);
                return;
            }
            self.seen.insert(key.clone(), self.records.len());
        }
        self.records.push(record);
    }

    fn read(&mut self, path: &Path) -> std::io::Result<()> {
        let mut reader = BufReader::new(File::open(path)?);
        let mut line = Vec::new();
        let mut found = Vec::new();
        loop {
            line.clear();
            if (&mut reader)
                .take(MAX_LINE_BYTES)
                .read_until(b'\n', &mut line)?
                == 0
            {
                return Ok(());
            }
            if line.len() as u64 == MAX_LINE_BYTES && !line.ends_with(b"\n") {
                reader.skip_until(b'\n')?;
                continue;
            }
            let Ok(line) = std::str::from_utf8(&line) else {
                continue;
            };
            if line.contains("\"usage\"") {
                usage_of_line(line, &mut found);
                for record in found.drain(..) {
                    self.add(record);
                }
            }
        }
    }
}

fn scan(projects: PathBuf, modified_since: Option<SystemTime>) -> Vec<UsageRecord> {
    let mut history = History::default();
    let mut folders = vec![projects];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            // Links are not followed, so no loop and nothing outside the folder.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
                continue;
            }
            if !kind.is_file() || path.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let old = modified_since.is_some_and(|since| {
                entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|modified| modified < since)
            });
            if !old && let Err(error) = history.read(&path) {
                tracing::debug!(%error, "skipped an unreadable transcript");
            }
        }
    }
    history.records
}

/// Every response the account's transcripts record, each counted once. `modified_since` leaves
/// out files not written since then.
pub async fn usage_history(
    config_dir: &Path,
    modified_since: Option<SystemTime>,
) -> Vec<UsageRecord> {
    let projects = config_dir.join("projects");
    tokio::task::spawn_blocking(move || scan(projects, modified_since))
        .await
        .unwrap_or_default()
}

/// Ids become path parts, so anything else is refused.
fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn effort_in(transcript: &str) -> Option<String> {
    transcript
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|e| {
            e["type"] == "assistant" && e["isMeta"] != true && e["isApiErrorMessage"] != true
        })
        .filter_map(|e| Some(e["effort"].as_str()?.trim().to_owned()))
        .rfind(|effort| !effort.is_empty())
}

/// The effort a subagent answered with, once its first reply is written.
pub(crate) async fn subagent_effort(
    config_dir: &Path,
    session_id: &str,
    task_id: &str,
) -> Option<String> {
    if !plain_id(session_id) || !plain_id(task_id) {
        return None;
    }
    // The project folder's name is derived from the working directory; find the session instead.
    let mut projects = tokio::fs::read_dir(config_dir.join("projects"))
        .await
        .ok()?;
    while let Ok(Some(project)) = projects.next_entry().await {
        let path = project
            .path()
            .join(session_id)
            .join("subagents")
            .join(format!("agent-{task_id}.jsonl"));
        let Ok(file) = tokio::fs::File::open(&path).await else {
            continue;
        };
        let mut start = Vec::new();
        file.take(EFFORT_READ_BYTES)
            .read_to_end(&mut start)
            .await
            .ok()?;
        return effort_in(&String::from_utf8_lossy(&start));
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn turn(message_id: &str, output: u64) -> String {
        json!({
            "type": "assistant", "timestamp": "2026-10-22T01:31:11.984Z", "sessionId": "s",
            "requestId": "req_1",
            "message": { "id": message_id, "model": "claude-opus-5-5", "usage": {
                "input_tokens": 4, "cache_read_input_tokens": 118_320,
                "cache_creation_input_tokens": 2676, "output_tokens": output,
                "output_tokens_details": { "thinking_tokens": 1700 }, "speed": "standard",
                "iterations": [
                    { "type": "message", "input_tokens": 2, "output_tokens": 141 },
                    { "type": "advisor_message", "model": "claude-fable-5-1",
                      "input_tokens": 54_204, "cache_creation_input_tokens": 500,
                      "cache_creation": { "ephemeral_1h_input_tokens": 300 },
                      "output_tokens": 4229,
                      "output_tokens_details": { "thinking_tokens": 5000 } },
                ],
            } },
        })
        .to_string()
    }

    #[test]
    fn dates_become_epoch_milliseconds() {
        assert_eq!(timestamp_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            timestamp_ms("2026-10-22T01:31:11.984Z"),
            Some(1_792_632_671_984)
        );
        assert_eq!(
            timestamp_ms("2026-10-22T03:31:11.984+02:00"),
            timestamp_ms("2026-10-22T01:31:11.984Z")
        );
        assert_eq!(timestamp_ms("yesterday"), None);
    }

    #[tokio::test]
    async fn each_response_counts_once_and_advisors_under_their_own_model() {
        let account = tempfile::tempdir().expect("temp dir");
        let project = account.path().join("projects/p");
        std::fs::create_dir_all(&project).expect("project");
        // The second block of the message has grown; a fork copies it into another file.
        let first = format!(
            "{}\n{}\nnot json \"usage\"\n",
            turn("msg_1", 10),
            turn("msg_1", 4506)
        );
        std::fs::write(project.join("a.jsonl"), first).expect("transcript");
        std::fs::write(project.join("b.jsonl"), turn("msg_1", 10)).expect("copy");
        std::fs::write(project.join("c.txt"), turn("msg_2", 1)).expect("other file");

        let records = usage_history(account.path(), None).await;
        let seen: Vec<_> = records
            .iter()
            .map(|r| {
                (
                    r.model.as_str(),
                    r.output_tokens,
                    r.reasoning_tokens,
                    r.cache_creation_1h_tokens,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("claude-fable-5-1", 4229, 4229, 300),
                ("claude-opus-5-5", 4506, 1700, 0),
            ]
        );
        assert_eq!(records[1].dedupe_key.as_deref(), Some("msg_1:req_1"));
        assert_eq!(records[1].timestamp_ms, 1_792_632_671_984);
    }

    #[tokio::test]
    async fn a_subagents_effort_is_that_of_its_latest_reply() {
        let account = tempfile::tempdir().expect("temp dir");
        let folder = account.path().join("projects/p/s1/subagents");
        std::fs::create_dir_all(&folder).expect("folder");
        let line = |effort: &str, meta: bool| {
            json!({ "type": "assistant", "effort": effort, "isMeta": meta }).to_string()
        };
        let text = [line("low", false), line("high", false), line("max", true)].join("\n");
        std::fs::write(folder.join("agent-t1.jsonl"), text).expect("transcript");
        assert_eq!(
            subagent_effort(account.path(), "s1", "t1").await.as_deref(),
            Some("high")
        );
        assert_eq!(subagent_effort(account.path(), "s1", "..").await, None);
        assert_eq!(subagent_effort(account.path(), "s2", "t1").await, None);
    }
}
