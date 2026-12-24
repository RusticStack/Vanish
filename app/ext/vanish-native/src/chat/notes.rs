//! Alerts with their titles, the insight blocks of Claude and the marks Codex leaves in its answers,
//! written as Markdown the text view shows.

use super::chips::Fences;

const ALERTS: [(&str, &str); 5] = [
    ("[!NOTE]", "Note"),
    ("[!TIP]", "Tip"),
    ("[!IMPORTANT]", "Important"),
    ("[!WARNING]", "Warning"),
    ("[!CAUTION]", "Caution"),
];
const INSIGHT: &str = "★ Insight";
/// What Codex suggests to ask next: only its words are shown.
const FOLLOWUP: &str = ":codex-followup[";
/// Codex puts its closing question between two lines of its own.
const QUESTION: &str = ":::question_for_user";

/// The text with these rewritten; none when it has none of them.
pub fn rewritten(text: &str) -> Option<String> {
    let alert = text.contains("[!");
    let insight = text.contains(INSIGHT);
    let codex = text.contains(FOLLOWUP) || text.contains(QUESTION);
    if !alert && !insight && !codex {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 64);
    let mut fences = Fences::default();
    // The indent of the open insight block.
    let mut block: Option<&str> = None;
    let mut question = false;
    for line in text.split_inclusive('\n') {
        let words = line.trim();
        if let Some(indent) = block {
            if fences.prose(line) && is_rule(words.trim_matches('`')) {
                block = None;
                out.push('\n');
            } else {
                let rest = line.strip_prefix(indent).unwrap_or(line);
                out.push_str(indent);
                out.push_str("> ");
                out.push_str(rest);
            }
            continue;
        }
        if !fences.prose(line) {
            out.push_str(line);
            continue;
        }
        if is_insight(words.trim_matches('`')) {
            let indent = &line[..line.len() - line.trim_start().len()];
            for quoted in ["> [!NOTE]", &format!("> **{INSIGHT}**"), ">"] {
                out.push_str(indent);
                out.push_str(quoted);
                out.push('\n');
            }
            block = Some(indent);
            continue;
        }
        if words.starts_with(QUESTION) {
            question = true;
            continue;
        }
        if question && words == ":::" {
            question = false;
            continue;
        }
        let quote = line.len() - line.trim_start_matches([' ', '>']).len();
        let title = ALERTS
            .iter()
            .find(|(mark, _)| line[quote..].trim_end().eq_ignore_ascii_case(mark))
            .filter(|_| line[..quote].contains('>') && line.ends_with('\n'));
        if let Some((_, title)) = title {
            let quote = line[..quote].trim_end();
            out.push_str(line);
            out.push_str(&format!("{quote} **{title}**\n{quote}\n"));
            continue;
        }
        match line.contains(FOLLOWUP) {
            true => out.push_str(&without_followups(line)),
            false => out.push_str(line),
        }
    }
    Some(out)
}

/// `★ Insight ─────`
fn is_insight(words: &str) -> bool {
    words
        .strip_prefix(INSIGHT)
        .is_some_and(|rest| is_rule(rest.trim()))
}

fn is_rule(words: &str) -> bool {
    words.chars().count() >= 3 && words.chars().all(|c| c == '─')
}

/// `:codex-followup[label]{prompt="…"}` as `label`.
fn without_followups(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some((before, after)) = rest.split_once(FOLLOWUP) {
        let Some((label, fields)) = after.split_once("]{") else {
            break;
        };
        let Some((_, end)) = fields.split_once("\"}") else {
            break;
        };
        out.push_str(before);
        out.push_str(label);
        rest = end;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_and_insights_get_titles() {
        let cases = [
            ("> [!TIP]\n> Do it.", "> [!TIP]\n> **Tip**\n>\n> Do it."),
            (
                "- a\n  > [!note]\n  > b\n",
                "- a\n  > [!note]\n  > **Note**\n  >\n  > b\n",
            ),
            (
                "`★ Insight ─────`\n- one\n\ntwo\n`─────`\nafter",
                "> [!NOTE]\n> **★ Insight**\n>\n> - one\n> \n> two\n\nafter",
            ),
            (
                "Try :codex-followup[the tests]{prompt=\"Run [them]\"} now",
                "Try the tests now",
            ),
            (
                "Done.\n:::question_for_user{id=1}\nWhich one?\n:::\n",
                "Done.\nWhich one?\n",
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(rewritten(text).as_deref(), Some(expected), "{text}");
        }
    }

    #[test]
    fn code_and_other_quotes_stay() {
        for text in [
            "```\n> [!TIP]\n★ Insight ───\n```\n",
            "> \\[!NOTE]\n> a\n",
            "[!NOTE]\n",
        ] {
            assert_eq!(rewritten(text).as_deref(), Some(text), "{text}");
        }
        assert_eq!(rewritten("Plain ★ words."), None);
    }
}
