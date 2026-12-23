//! `fs/read_text_file`, confined to the session's folders.
//!
//! Replaces `AntigravityClientFiles.ts`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::policy::{canonical_for_containment, is_within};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const NOT_FOUND: i64 = -32002;

/// The result of a read, or the JSON-RPC error code and message to answer with.
///
/// # Errors
///
/// When the path is outside `cwd` and `roots`, or is not a readable text file.
pub async fn read_text_file(
    params: Value,
    cwd: PathBuf,
    roots: Vec<PathBuf>,
) -> Result<Value, (i64, String)> {
    tokio::task::spawn_blocking(move || read(&params, &cwd, &roots))
        .await
        .unwrap_or_else(|_| Err((INTERNAL_ERROR, "Could not read the file.".into())))
}

fn read(params: &Value, cwd: &Path, roots: &[PathBuf]) -> Result<Value, (i64, String)> {
    let requested = params["path"].as_str().unwrap_or_default();
    let outside = || {
        (
            INVALID_PARAMS,
            format!("Path '{requested}' is outside the session workspace."),
        )
    };
    if requested.is_empty() {
        return Err(outside());
    }
    // `join` keeps an absolute path as it is.
    let path = canonical_for_containment(&cwd.join(requested)).ok_or_else(outside)?;
    let allowed = std::iter::once(cwd)
        .chain(roots.iter().map(PathBuf::as_path))
        .filter_map(canonical_for_containment)
        .any(|root| is_within(&path, &root));
    if !allowed {
        return Err(outside());
    }
    let info = std::fs::metadata(&path)
        .map_err(|_| (NOT_FOUND, format!("File '{requested}' not found.")))?;
    if !info.is_file() || info.len() > MAX_BYTES {
        return Err((
            INVALID_PARAMS,
            format!("File '{requested}' is not a readable text file under {MAX_BYTES} bytes."),
        ));
    }
    let bytes = std::fs::read(&path)
        .map_err(|_| (INTERNAL_ERROR, format!("Could not read '{requested}'.")))?;
    let text = String::from_utf8(bytes).map_err(|_| {
        (
            INVALID_PARAMS,
            format!("File '{requested}' is not a UTF-8 text file."),
        )
    })?;
    if text.contains('\0') {
        return Err((
            INVALID_PARAMS,
            format!("File '{requested}' contains binary data."),
        ));
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let line = params["line"].as_u64();
    let limit = params["limit"].as_u64();
    if line.is_none() && limit.is_none() {
        return Ok(json!({"content": text}));
    }
    // ACP lines count from 1; `limit` is a number of lines.
    let skip = usize::try_from(line.unwrap_or(1).saturating_sub(1)).unwrap_or(usize::MAX);
    let take = usize::try_from(limit.unwrap_or(u64::MAX)).unwrap_or(usize::MAX);
    let selected: Vec<&str> = text.split('\n').skip(skip).take(take).collect();
    Ok(json!({"content": selected.join("\n")}))
}
