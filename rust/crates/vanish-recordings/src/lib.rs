//! The recordings of the TypeScript server (T3 Code) under the names of Vanish. Tests only.
//!
//! The recordings stay as they were made. [`renamed`] is the one place that knows which name
//! became which; a test of this crate holds the sources of the workspace and the app against it.

/// What takes the place of a name that starts with `t3`, whatever stands before it. The first
/// that fits counts.
const NAMES: [(&str, &str); 16] = [
    ("t3code@users.noreply.github.com", "vanish@localhost"),
    ("T3 Code", "Vanish"),
    ("T3CODE", "VANISH"),
    ("T3Code", "Vanish"),
    ("T3_", "VANISH_"),
    ("T3Launcher", "VanishLauncher"),
    ("T3ProjectFile", "VanishProjectFile"),
    ("T3Storage", "VanishStorage"),
    ("t3Home", "vanishHome"),
    ("t3McpApp", "vanishMcpApp"),
    ("t3mcpapp", "vanishmcpapp"),
    ("T3-code", "Vanish"),
    ("T3code", "Vanish"),
    ("t3-code", "vanish"),
    ("t3_code", "vanish"),
    ("t3code", "vanish"),
];

/// Headers that had no `x-` in some places.
const HEADERS: [&str; 2] = ["t3-direct-tools", "t3-tool-exposure"];

/// The file at a project's root as the original knows it, for tests that run both side by side.
pub const ORIGINAL_PROJECT_FILE: &str = "t3.json";
/// The branch prefix the original's settings start with, which its recorded digests count in.
pub const ORIGINAL_BRANCH_PREFIX: &str = "t3";

/// Text of the TypeScript server, plain or as JSON, with the names Vanish has.
#[must_use]
pub fn renamed(recorded: &str) -> String {
    // Beside a `t2`, `t3` is a number.
    let counted = ["\"t2\"", ":t2:"].iter().any(|id| recorded.contains(id));
    let mut out = String::with_capacity(recorded.len());
    let mut done = 0;
    let bytes = recorded.as_bytes();
    let mut at = 0;
    while let Some(found) = bytes[at..]
        .windows(2)
        .position(|pair| pair[1] == b'3' && pair[0].eq_ignore_ascii_case(&b't'))
    {
        at += found;
        let (before, name) = (&recorded[..at], &recorded[at..]);
        let number =
            counted && !name[2..].starts_with(['-', '_', '/', '.']) && name.starts_with('t');
        let Some((old, new)) = translated(before, name).filter(|(old, _)| !(number && *old == 2))
        else {
            at += 2;
            continue;
        };
        out.push_str(&recorded[done..at]);
        out.push_str(&new);
        at += old;
        done = at;
    }
    out.push_str(&recorded[done..]);
    out
}

/// The length of the old name `name` starts with, and the new one.
fn translated(before: &str, name: &str) -> Option<(usize, String)> {
    // The scopes of a sign in that only the TypeScript client asks for.
    if before.ends_with("urn:") {
        return None;
    }
    let letter = |c: char| c.is_ascii_alphanumeric();
    let starts_word = !before.ends_with(letter)
        // The `n` of a line break in JSON is no part of the word, nor is a colon in an address.
        || ["\\n", "\\r", "\\t", "%3A", "%253A", "%25253A"]
            .iter()
            .any(|escape| before.ends_with(escape));
    if let Some(header) = HEADERS.iter().find(|header| name.starts_with(**header)) {
        let mark = if before.ends_with("x-") { "" } else { "x-" };
        return Some((header.len(), format!("{mark}vanish{}", &header[2..])));
    }
    let camel = name.starts_with("T3") && before.ends_with(|c: char| c.is_ascii_lowercase());
    if (starts_word || camel)
        && let Some((old, new)) = NAMES.iter().find(|(old, _)| name.starts_with(old))
    {
        return Some((old.len(), (*new).to_owned()));
    }
    let ends_word = !name[2..].starts_with(letter);
    let all = camel && before.ends_with("all") || before.ends_with("nknown");
    // `first-t3` counts something.
    let counts = before.ends_with('-')
        && !before.ends_with("unknown-")
        && !name[2..].starts_with(['-', '_', '/', '.', ':']);
    ((starts_word || all) && ends_word && !counts).then(|| {
        let new = if name.starts_with('T') {
            "Vanish"
        } else {
            "vanish"
        };
        (2, new.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::renamed;

    #[test]
    fn names_change_and_other_text_stays() {
        for (old, new) in [
            (
                "mcp__t3-code__t3_thread_read",
                "mcp__vanish__vanish_thread_read",
            ),
            (
                "t3_code_orchestration t3-code-direct",
                "vanish_orchestration vanish-direct",
            ),
            (
                "T3-code.t3_thread_read T3code",
                "Vanish.vanish_thread_read Vanish",
            ),
            (r"done.\nT3 server", r"done.\nVanish server"),
            (
                "_t3/empty not_a_t3_environment",
                "_vanish/empty not_a_vanish_environment",
            ),
            (
                "x-t3-direct-tools t3-direct-tools",
                "x-vanish-direct-tools x-vanish-direct-tools",
            ),
            (
                "allT3 isT3Storage t3Home",
                "allVanish isVanishStorage vanishHome",
            ),
            (
                "T3CODE_HOME T3_WORKTREE_ROOT",
                "VANISH_HOME VANISH_WORKTREE_ROOT",
            ),
            ("refs/t3/x t3code/pr-1", "refs/vanish/x vanish/pr-1"),
            (
                "mcp%253At3-code%3A1 unknown-t3",
                "mcp%253Avanish%3A1 unknown-vanish",
            ),
        ] {
            assert_eq!(renamed(old), new);
        }
        for text in [
            "urn:t3:x",
            "@t3tools/shared",
            r#"["t2","t3","run:t3:1"]"#,
            "JVoT386mp",
            "Int32",
            "next3 T3Blbk",
            "käse",
            "turn-t3 ",
        ] {
            assert_eq!(renamed(text), text);
        }
    }
}
