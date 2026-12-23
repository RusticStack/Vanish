//! Usage of requests that leave no rollout (`thread/sample`), written as rollout lines into
//! the server's own state so the scanner counts them, once.

use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::time;

#[derive(Debug, thiserror::Error)]
pub enum SampleError {
    #[error("Failed to record Codex sample usage (usage.decode).")]
    Decode,
    #[error("Failed to record Codex sample usage (usage.mkdir).")]
    Mkdir(#[source] std::io::Error),
    #[error("Failed to record Codex sample usage (usage.append).")]
    Append(#[source] std::io::Error),
}

/// One `thread/sample` answer.
#[derive(Debug, Clone, Copy)]
pub struct Sample<'a> {
    pub instance_id: &'a str,
    pub native_thread_id: &'a str,
    pub native_turn_id: &'a str,
    pub model: &'a str,
    pub service_tier: Option<&'a str>,
    /// With `responseId`, `inputTokens`, `cachedInputTokens` and `outputTokens`.
    pub response: &'a Value,
}

pub(crate) fn directory(state_dir: &Path, instance_id: &str) -> PathBuf {
    state_dir
        .join("usage")
        .join("codex-samples")
        .join(crate::sources::folder_name(instance_id))
}

// As JavaScript's `encodeURIComponent`, which named the files.
fn file_name(thread_id: &str) -> String {
    let mut name = String::new();
    for byte in thread_id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            name.push(char::from(byte));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(name, "%{byte:02X}");
        }
    }
    name + ".jsonl"
}

/// Older servers omit usage and some providers cannot count tokens; then nothing is written.
pub(crate) fn record(state_dir: &Path, sample: Sample<'_>) -> Result<(), SampleError> {
    let response = sample.response.as_object().ok_or(SampleError::Decode)?;
    let response_id = match response.get("responseId") {
        None => "",
        Some(id) => id.as_str().ok_or(SampleError::Decode)?,
    };
    let tokens = |name: &str| match response.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or(SampleError::Decode),
    };
    let (input, cached, output) = (
        tokens("inputTokens")?,
        tokens("cachedInputTokens")?,
        tokens("outputTokens")?,
    );
    let (Some(input), Some(cached), Some(output)) = (input, cached, output) else {
        return Ok(());
    };
    if response_id.is_empty() {
        return Ok(());
    }
    if cached > input {
        return Err(SampleError::Decode);
    }
    let lines = [
        json!({"type": "session_meta", "payload": {"id": sample.native_thread_id}}),
        json!({"type": "turn_context",
            "payload": {"model": sample.model, "turn_id": sample.native_turn_id}}),
        json!({"type": "event_msg", "payload": {"type": "thread_settings_applied",
            "thread_settings": {"service_tier": sample.service_tier}}}),
        json!({"type": "token_usage_record", "timestamp": time::iso(time::now_ms()),
            "payload": {"response_id": response_id, "usage": {
                "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output}}}),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    let directory = directory(state_dir, sample.instance_id);
    std::fs::create_dir_all(&directory).map_err(SampleError::Mkdir)?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join(file_name(sample.native_thread_id)))
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(SampleError::Append)
}
