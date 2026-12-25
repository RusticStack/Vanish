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

use std::path::Path;

use serde_json::Value;
use tokio::io::AsyncReadExt;

/// How far into a subagent's transcript its first reply is looked for.
const EFFORT_READ_BYTES: u64 = 512 * 1024;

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
