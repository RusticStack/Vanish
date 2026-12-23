//! The diff shown for a file change.

use std::fmt::Write as _;

use crate::event::{FileChange, FileOperation};

/// Quotes a path for a Git patch header when it holds characters Git would escape.
fn quote(path: &str) -> String {
    if !path
        .chars()
        .any(|c| c == '"' || c == '\\' || c.is_ascii_control())
    {
        return path.to_owned();
    }
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{7}' => out.push_str("\\a"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{b}' => out.push_str("\\v"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if c.is_ascii_control() => {
                let _ = write!(out, "\\{:03o}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Like [`quote`], but always inside quotes so whitespace stays in one token.
fn quoted(path: &str) -> String {
    let inner = quote(path);
    if inner.starts_with('"') {
        inner
    } else {
        format!("\"{inner}\"")
    }
}

/// The diff to show for one tool call.
pub(crate) fn display_patch(changes: &[FileChange]) -> String {
    match changes {
        [] => String::new(),
        // A lone added or deleted file's contents can themselves look like a patch.
        [only]
            if (only.operation == FileOperation::Update && only.move_path.is_none())
                || (only.operation != FileOperation::Update && only.diff.is_empty()) =>
        {
            only.diff.clone()
        }
        changes => changes.iter().map(section).collect(),
    }
}

/// Diff parsers split at Git headers once one exists, so every file needs its own.
fn section(change: &FileChange) -> String {
    let FileChange {
        path,
        operation,
        move_path,
        diff,
    } = change;
    let update = *operation == FileOperation::Update;
    let new_path = move_path.as_deref().filter(|_| update).unwrap_or(path);
    // Without Git's rename headers, a viewer shows a move as an edit of the new path.
    let rename = if new_path == path {
        String::new()
    } else {
        let similarity = if diff.lines().any(|line| line.starts_with("@@")) {
            0
        } else {
            100
        };
        format!(
            "similarity index {similarity}%\nrename from {}\nrename to {}\n",
            quote(path),
            quote(new_path)
        )
    };
    let header = format!(
        "diff --git {} {}\n{rename}",
        quoted(&format!("a/{path}")),
        quoted(&format!("b/{new_path}"))
    );
    let mut text = if update && diff.starts_with("diff --git ") {
        diff.clone()
    } else if update && diff.starts_with("--- ") {
        format!("{header}{diff}")
    } else {
        let hunks = if !update && !diff.is_empty() {
            whole_file_hunk(diff, *operation == FileOperation::Add)
        } else {
            diff.clone()
        };
        let before = match operation {
            FileOperation::Add => "/dev/null".to_owned(),
            _ => quoted(&format!("a/{path}")),
        };
        let after = match operation {
            FileOperation::Delete => "/dev/null".to_owned(),
            _ => quoted(&format!("b/{new_path}")),
        };
        let mode = match operation {
            FileOperation::Add => "new file mode 100644\n",
            FileOperation::Delete => "deleted file mode 100644\n",
            FileOperation::Update => "",
        };
        format!("{header}{mode}--- {before}\n+++ {after}\n{hunks}")
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Codex records added and deleted files as their raw contents.
fn whole_file_hunk(contents: &str, added: bool) -> String {
    let (body, final_newline) = match contents.strip_suffix('\n') {
        Some(body) => (body, true),
        None => (contents, false),
    };
    let lines: Vec<&str> = body.split('\n').collect();
    let range = format!("1,{}", lines.len());
    let (old, new, sign) = if added {
        ("0,0", range.as_str(), '+')
    } else {
        (range.as_str(), "0,0", '-')
    };
    let mut out = format!("@@ -{old} +{new} @@\n");
    for line in lines {
        let _ = writeln!(out, "{sign}{line}");
    }
    if !final_newline {
        out.push_str("\\ No newline at end of file\n");
    }
    out
}
