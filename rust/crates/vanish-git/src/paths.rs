//! Path arithmetic as the TypeScript server does it, and Git's C-style path quoting.

use std::path::{Component, Path, PathBuf};

/// `path.join`: separators in either spelling become the platform's.
pub(crate) fn join(base: impl AsRef<Path>, rest: impl AsRef<Path>) -> PathBuf {
    let mut joined = base.as_ref().as_os_str().to_owned();
    joined.push(std::path::MAIN_SEPARATOR_STR);
    joined.push(rest.as_ref());
    normalize(Path::new(&joined))
}

/// `path.resolve`: `target` itself when absolute, otherwise under `base`, without `.` or `..`.
pub(crate) fn resolve(base: impl AsRef<Path>, target: impl AsRef<Path>) -> PathBuf {
    let target = target.as_ref();
    if target.is_absolute() {
        normalize(target)
    } else {
        normalize(&base.as_ref().join(target))
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `realpath`, without Windows' verbatim prefix; the path itself when it cannot be resolved.
pub(crate) async fn real_path(path: impl AsRef<Path>) -> PathBuf {
    let owned = path.as_ref().to_path_buf();
    let resolved = tokio::task::spawn_blocking(move || dunce::canonicalize(owned)).await;
    match resolved {
        Ok(Ok(resolved)) => resolved,
        _ => path.as_ref().to_path_buf(),
    }
}

/// Whether `path` is `parent` or lies inside it. Windows compares names without case.
pub(crate) fn is_within(parent: &Path, path: &Path) -> bool {
    let mut parts = path.components();
    parent.components().all(|expected| {
        parts.next().is_some_and(|actual| {
            if cfg!(windows) {
                actual.as_os_str().to_string_lossy().to_lowercase()
                    == expected.as_os_str().to_string_lossy().to_lowercase()
            } else {
                actual == expected
            }
        })
    })
}

/// Quotes a path the way Git does in patch headers and `--index-info` input.
#[must_use]
pub fn quote_git_path(path: &str) -> String {
    let needs_quotes = path
        .chars()
        .any(|c| matches!(c, '"' | '\\' | '\x00'..='\x1f' | '\x7f'));
    if !needs_quotes {
        return path.to_owned();
    }
    let mut quoted = String::from("\"");
    for character in path.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\x07' => quoted.push_str("\\a"),
            '\x08' => quoted.push_str("\\b"),
            '\t' => quoted.push_str("\\t"),
            '\n' => quoted.push_str("\\n"),
            '\x0b' => quoted.push_str("\\v"),
            '\x0c' => quoted.push_str("\\f"),
            '\r' => quoted.push_str("\\r"),
            '\x00'..='\x1f' | '\x7f' => {
                quoted.push_str(&format!("\\{:03o}", u32::from(character)));
            }
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

/// Undoes [`quote_git_path`], with or without the surrounding quotes. Octal escapes are bytes.
#[must_use]
pub fn unquote_git_path(token: &str) -> String {
    let body = token
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(token);
    let input = body.as_bytes();
    let mut bytes = Vec::with_capacity(input.len());
    let mut at = 0;
    while at < input.len() {
        if input[at] != b'\\' {
            bytes.push(input[at]);
            at += 1;
            continue;
        }
        let Some(&escaped) = input.get(at + 1) else {
            bytes.push(b'\\');
            break;
        };
        let named = match escaped {
            b'"' => Some(b'"'),
            b'\\' => Some(b'\\'),
            b'a' => Some(0x07),
            b'b' => Some(0x08),
            b'f' => Some(0x0c),
            b'n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b't' => Some(b'\t'),
            b'v' => Some(0x0b),
            _ => None,
        };
        if let Some(byte) = named {
            bytes.push(byte);
            at += 2;
            continue;
        }
        match input.get(at + 1..at + 4) {
            Some(octal) if octal.iter().all(|b| (b'0'..=b'7').contains(b)) => {
                let value = octal
                    .iter()
                    .fold(0_u32, |value, b| value * 8 + u32::from(b - b'0'));
                bytes.push(value as u8);
                at += 4;
            }
            // An unknown escape stands for the character itself.
            _ => at += 1,
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
