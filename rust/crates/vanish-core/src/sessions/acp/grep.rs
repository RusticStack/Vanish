//! Grep tool text as one result per matched line (`packages/shared/src/grepOutput.ts`).

use std::sync::LazyLock;

use regex::Regex;
use vanish_contracts::OrchestrationV2FileSearchResult as Match;

/// Matched text shares one budget; later matches keep their file and line without the text.
const PREVIEW_BUDGET: usize = 8_000;
const NOTE_CHARS: usize = 500;

struct Patterns {
    summary: Regex,
    heading: Regex,
    numbered: Regex,
    context: Regex,
    inline: Regex,
    positive_inline: Regex,
    indented: Regex,
    bare_number: Regex,
}

static PATTERNS: LazyLock<Option<Patterns>> = LazyLock::new(|| {
    let regex = |pattern| Regex::new(pattern).ok();
    Some(Patterns {
        summary: regex(
            r"(?i)^(?:Found \d+ (?:match(?:es)?|files?)|No (?:files|matches) found)(?:$|[\s:(]|[.!]+$)",
        )?,
        heading: regex(r"^File: (.+)$")?,
        numbered: regex(r"^\s*(?:(?:Line |L)(\d+): ?|(\d+):)(.*)$")?,
        context: regex(r"^\s*\d+-")?,
        inline: regex(r"^(\S.*?):(\d+):(.*)$")?,
        positive_inline: regex(r"^(\S.*?):(0*[1-9]\d*):(.*)$")?,
        indented: regex(r"^\s+Line \d+:")?,
        bare_number: regex(r"^\d+:")?,
    })
});

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Heading,
    Inline,
}

fn found<'a>(
    patterns: &Patterns,
    line: &'a str,
    searched: Option<&'a str>,
) -> Option<(&'a str, u64, &'a str)> {
    // -H repeats the searched file's name, which may itself hold ":N:".
    if let Some(root) = searched
        && let Some(rest) = line
            .strip_prefix(root)
            .and_then(|rest| rest.strip_prefix(':'))
        && let Some((number, text)) = rest.split_once(':')
        && let Ok(number) = number.parse()
    {
        return Some((root, number, text));
    }
    let parts = |regex: &Regex| {
        let found = regex.captures(line)?;
        let part = |index| found.get(index).map_or("", |part| part.as_str());
        Some((part(1), part(2).parse().ok()?, part(3)))
    };
    match parts(&patterns.inline)? {
        zero @ (_, 0, _) => Some(parts(&patterns.positive_inline).unwrap_or(zero)),
        found => Some(found),
    }
}

/// ripgrep's `path:line:text` and `--heading` forms and the `File:` / `LN:` form. `None` unless
/// every line fits, so listings, errors and prose stay as they came. `one_file`: `root` is a
/// file, which ripgrep prints no name for.
pub(super) fn parse(output: &str, root: &str, one_file: bool) -> Option<Vec<Match>> {
    let patterns = PATTERNS.as_ref()?;
    let lines: Vec<&str> = output.lines().collect();
    let names_root = |line: &str| {
        one_file
            && (line == root
                || line
                    .strip_prefix(root)
                    .and_then(|rest| rest.strip_prefix(':'))
                    .is_some_and(|rest| patterns.bare_number.is_match(rest)))
    };
    let mut file: Option<&str> = None;
    if one_file
        && lines.iter().all(|line| {
            line.trim().is_empty()
                || ((patterns.bare_number.is_match(line)
                    || patterns.context.is_match(line)
                    || *line == "--")
                    && *line != root
                    && !line.starts_with(&format!("{root}:")))
        })
    {
        file = Some(root);
    }
    let mut matches: Vec<(&str, u64, &str)> = Vec::new();
    let mut notes: Vec<&str> = Vec::new();
    let mut layout: Option<Layout> = None;
    for (index, line) in lines.iter().copied().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if layout == Some(Layout::Heading) {
                file = None;
            }
            continue;
        }
        if matches!(trimmed, "--" | "---") || patterns.summary.is_match(trimmed) {
            continue;
        }
        if let Some(heading) = patterns.heading.captures(trimmed)
            && !names_root(line)
        {
            file = heading.get(1).map(|name| name.as_str());
            layout = None;
            continue;
        }
        let next = lines.get(index + 1).copied().unwrap_or_default();
        let inline = found(patterns, line, one_file.then_some(root));
        // Context lines before a numeric file name cannot be told from a match.
        if let Some((name, number, _)) = inline {
            let before = index
                .checked_sub(1)
                .and_then(|before| lines.get(before))
                .zip(number.checked_sub(1))
                .is_some_and(|(line, before)| {
                    number > 1 && line.starts_with(&format!("{name}-{before}-"))
                });
            if before || next.starts_with(&format!("{name}-{}-", number + 1)) {
                return None;
            }
        }
        if let Some(name) = file {
            if let Some(numbered) = patterns.numbered.captures(line) {
                let number = numbered.get(1).or_else(|| numbered.get(2))?.as_str();
                let text = numbered.get(3).map_or("", |text| text.as_str());
                matches.push((name, number.parse().ok()?, text));
                continue;
            }
            if patterns.context.is_match(line) {
                return None;
            }
        }
        let colon_heading = line
            .trim_end()
            .strip_suffix(':')
            .filter(|name| name.starts_with(|first: char| !first.is_whitespace()));
        if layout != Some(Layout::Inline) && patterns.bare_number.is_match(next) {
            // Two inline rows can also look like a bare heading and its numbered match.
            if layout.is_none()
                && !(one_file && line == root)
                && patterns.inline.is_match(next)
                && patterns.inline.is_match(trimmed)
            {
                return None;
            }
            file = Some(line);
            layout = Some(Layout::Heading);
            continue;
        }
        if let Some(found) = inline
            && !(colon_heading.is_some() && patterns.indented.is_match(next))
        {
            layout = Some(Layout::Inline);
            matches.push(found);
            continue;
        }
        if colon_heading.is_some() {
            file = colon_heading;
            layout = None;
        } else if trimmed.starts_with('(') && trimmed.ends_with(')') {
            notes.push(trimmed);
        } else if !line.trim_end().contains(char::is_whitespace) {
            // With no numbered match after it, only a path without spaces can be a heading.
            file = Some(line);
            layout = None;
        } else {
            return None;
        }
    }
    if matches.is_empty()
        || matches
            .iter()
            .any(|(name, number, _)| *number < 1 || name.trim().is_empty())
    {
        return None;
    }
    let note: String = notes.join("\n").chars().take(NOTE_CHARS).collect();
    let mut budget = PREVIEW_BUDGET.saturating_sub(note.chars().count());
    let mut results: Vec<Match> = matches
        .into_iter()
        .map(|(name, line, text)| {
            let length = text.chars().count();
            let fits = length <= budget;
            if fits {
                budget -= length;
            }
            Match {
                file_name: name.to_owned(),
                line: Some(line),
                column: None,
                preview: fits.then(|| text.to_owned()),
            }
        })
        .collect();
    if !note.is_empty() {
        results.push(Match {
            file_name: root.to_owned(),
            line: None,
            column: None,
            preview: Some(note),
        });
    }
    Some(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(output: &str, one_file: bool) -> Option<Vec<(String, Option<u64>, Option<String>)>> {
        Some(
            parse(output, "src/a.rs", one_file)?
                .into_iter()
                .map(|found| (found.file_name, found.line, found.preview))
                .collect(),
        )
    }

    fn row(name: &str, line: u64, text: &str) -> (String, Option<u64>, Option<String>) {
        (name.to_owned(), Some(line), Some(text.to_owned()))
    }

    #[test]
    fn reads_the_known_forms_and_leaves_the_rest() {
        assert_eq!(
            rows("src/a.rs:3:fn a()\nC:/b.rs:12:x: y\n(truncated)", false),
            Some(vec![
                row("src/a.rs", 3, "fn a()"),
                row("C:/b.rs", 12, "x: y"),
                ("src/a.rs".to_owned(), None, Some("(truncated)".to_owned())),
            ])
        );
        assert_eq!(
            rows("src/b.rs\n3:one\n4:two\n\nsrc/c.rs\n1:three\n", false),
            Some(vec![
                row("src/b.rs", 3, "one"),
                row("src/b.rs", 4, "two"),
                row("src/c.rs", 1, "three"),
            ])
        );
        assert_eq!(
            rows("Found 1 match\nFile: src/d.rs\nL7: seven", false),
            Some(vec![row("src/d.rs", 7, "seven")])
        );
        assert_eq!(rows("5:five", true), Some(vec![row("src/a.rs", 5, "five")]));
        assert_eq!(rows("no such directory here", false), None);
        assert_eq!(rows("a.rs:3:x\na.rs-4-context", false), None);
    }
}
