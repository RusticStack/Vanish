//! What a finished shell command did to pull requests, read from its text: opened, merged or
//! closed one, or pushed (`PullRequestSyncReactor.ts`, `sourceControlDefinitions.ts`).

use std::collections::BTreeSet;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use vanish_github::pull::PullRef;

/// Where a shell starts a command, past `NAME=value` assignments and wrappers like `timeout 60`.
/// `gh pr create` anywhere else, as in `echo "gh pr create"`, is text, not a command that runs.
macro_rules! at_command_start {
    ($command:literal) => {
        concat!(
            r"(?:^|[;&|({`\n]|\b(?:do|then|else)\s)\s*(?:(?:\w+=\S*|env|time|nohup|timeout\s+\S+)\s+)*",
            $command
        )
    };
}

/// The patterns of this module. They are constants; one that does not compile matches nothing.
struct Pattern(LazyLock<Option<Regex>>);

macro_rules! pattern {
    ($name:ident, $source:expr) => {
        static $name: Pattern = Pattern(LazyLock::new(|| Regex::new($source).ok()));
    };
}

impl Pattern {
    fn is_match(&self, text: &str) -> bool {
        self.0.as_ref().is_some_and(|regex| regex.is_match(text))
    }

    fn captures<'t>(&self, text: &'t str) -> Option<regex::Captures<'t>> {
        self.0.as_ref()?.captures(text)
    }

    fn captures_at<'t>(&self, text: &'t str, at: usize) -> Option<regex::Captures<'t>> {
        self.0.as_ref()?.captures_at(text, at)
    }

    fn find_iter<'t>(&'static self, text: &'t str) -> impl Iterator<Item = regex::Match<'t>> {
        self.0
            .as_ref()
            .into_iter()
            .flat_map(move |regex| regex.find_iter(text))
    }

    /// The matches that end their shell word: `gh pr create#x` runs another command.
    fn commands(&'static self, code: &str) -> usize {
        self.find_iter(code)
            .filter(|found| {
                code[found.end()..]
                    .chars()
                    .next()
                    .is_none_or(|c| c.is_whitespace() || matches!(c, ';' | '&' | '|' | ')'))
            })
            .count()
    }
}

pattern!(CREATE, r"\bgh\s+pr\s+(?:create|new)\b");
pattern!(
    CREATE_RUN,
    at_command_start!(r"\bgh\s+pr\s+(?:create|new)\b")
);
pattern!(
    PUSH_RUN,
    at_command_start!(
        r"(?:git(?:\s+-[cC]\s+\S+)*\s+push|gh\s+stack\s+(?:push|submit)|jj\s+git\s+push)"
    )
);
pattern!(CLOSE, r"\bgh\s+(?:pr\s+(?:merge|close)|stack\s+merge)\b");
// Commands that print other pull requests' URLs, so output beside them proves nothing.
pattern!(LISTS, r"\bgh\s+(?:pr\s+(?:list|status)|search\s+prs|api)\b");
pattern!(SEPARATOR, r"&&|\|\||[;|\n]");
// Codex runs each command as `/bin/zsh -lc <script>`, quoting the script in pieces such as
// `"a "'`b`'" c"`.
pattern!(
    WRAPPER,
    r#"^\s*(?:\S*/)?(?:ba|z|da|k)?sh\s+-l?c\s+(["'][\s\S]*)$"#
);
pattern!(
    WORD_PIECE,
    r#""((?:\\[\s\S]|[^"\\])*)"|'([^']*)'|\\([\s\S])|(\S)"#
);
pattern!(
    CLOSE_WRAPPER,
    r#"^\S+ -l?c ((?:"(?:\\[\s\S]|[^"\\])*"|'[^']*')+)$"#
);
// A quoted or bare shell word. An unclosed quote, as `cd x && /bin/zsh -lc "gh pr merge 19"`
// leaves after the match, runs to the end.
pattern!(
    WORD,
    r#""((?:\\[\s\S]|[^"\\])*)"?|'([^']*)'?|((?:\\[\s\S]|[^\s"'\\])+)"#
);
pattern!(CLOSED_QUOTE, r#"^(?:"(?:\\[\s\S]|[^"\\])*"|'[^']*')"#);
// A whole word that names one, so a number inside `--subject "Release 20"` does not.
pattern!(NAMED, r"^#?(\d+)$|^(?:[^\s-]\S*)?/pulls?/(\d+)/?$");

/// `text` without the backslashes before the characters `escapes` accepts.
fn unescape(text: &str, escapes: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(next) if c == '\\' && escapes(*next) => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    out
}

fn double_quoted(text: &str) -> String {
    unescape(text, |c| matches!(c, '"' | '\\' | '$' | '`'))
}

/// The script a shell input runs, unwrapped from Codex's `sh -lc`.
fn script_of(input: &str) -> String {
    let Some(wrapped) = WRAPPER.captures(input).and_then(|found| found.get(1)) else {
        return input.to_owned();
    };
    let wrapped = wrapped.as_str();
    let mut script = String::with_capacity(wrapped.len());
    let mut at = 0;
    while let Some(piece) = WORD_PIECE.captures_at(wrapped, at) {
        at = piece.get(0).map_or(wrapped.len(), |whole| whole.end());
        match piece.get(1) {
            Some(double) => script.push_str(&double_quoted(double.as_str())),
            None => script.extend((2..5).find_map(|i| piece.get(i)).map(|m| m.as_str())),
        }
    }
    script
}

/// The length of the character at `at`, or 0 at the end.
fn width(script: &str, at: usize) -> usize {
    script[at..].chars().next().map_or(0, char::len_utf8)
}

/// Past a backslash at `at` and what it escapes.
fn past_escape(script: &str, at: usize) -> usize {
    at + 1 + width(script, at + 1)
}

/// The end and the tag of a heredoc opener (`<<'EOF'`) at `at`.
fn heredoc_opener(script: &str, at: usize) -> Option<(usize, &str)> {
    let rest = script[at..].strip_prefix("<<")?;
    let rest = rest.strip_prefix('-').unwrap_or(rest);
    let rest = rest.trim_start_matches([' ', '\t']);
    let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"'));
    let rest = quote.map_or(rest, |quote| rest.strip_prefix(quote).unwrap_or(rest));
    let length = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let (tag, rest) = rest.split_at(length);
    let rest = match quote {
        Some(quote) => rest.strip_prefix(quote)?,
        None => rest,
    };
    (!tag.is_empty()).then_some((script.len() - rest.len(), tag))
}

fn newline_from(script: &str, at: usize) -> Option<usize> {
    script.get(at..)?.find('\n').map(|found| at + found)
}

/// Where a heredoc body after the newline at `newline` ends, or the end of the script.
fn heredoc_body_end(script: &str, newline: usize, tag: &str) -> usize {
    let mut start = Some(newline);
    while let Some(at) = start {
        let next = newline_from(script, at + 1);
        let end = next.unwrap_or(script.len());
        if script[at + 1..end].trim() == tag {
            return end;
        }
        start = next;
    }
    script.len()
}

/// Where a double-quoted string opened at `at` ends. A heredoc that `$(` opens inside it is read
/// first.
fn double_quote_end(script: &str, at: usize) -> usize {
    let bytes = script.as_bytes();
    let mut index = at + 1;
    while index < script.len() {
        match bytes[index] {
            b'"' => return index + 1,
            b'\\' => index = past_escape(script, index),
            b'$' if bytes.get(index + 1) == Some(&b'(') => {
                let mut opener = index + 2;
                while opener < script.len()
                    && !matches!(bytes[opener], b'"' | b'(' | b')')
                    && !bytes[opener..].starts_with(b"<<")
                {
                    opener += 1;
                }
                index = heredoc_opener(script, opener)
                    .and_then(|(end, tag)| {
                        let newline = newline_from(script, end)?;
                        Some(heredoc_body_end(script, newline, tag))
                    })
                    .unwrap_or(index + 2);
            }
            _ => index += width(script, index),
        }
    }
    script.len()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Escape,
    Text,
    /// A heredoc body and where its opener stands.
    Heredoc(usize),
}

/// Text a script carries rather than runs.
#[derive(Debug, Clone, Copy)]
struct Carried {
    start: usize,
    end: usize,
    kind: Kind,
}

/// Escapes, quoted strings, comments and heredoc bodies, read in one left-to-right scan as the
/// shell does. A `#` opens a comment only where an unquoted, unescaped separator comes before it. An
/// unclosed quote carries the rest of the script.
fn carried_text(script: &str) -> Vec<Carried> {
    let bytes = script.as_bytes();
    let mut pieces = Vec::new();
    let mut pending: Vec<(usize, &str)> = Vec::new();
    let mut word_start = true;
    let mut index = 0;
    while index < script.len() {
        let rest = &script[index..];
        let to = |found: Option<usize>, past: usize| {
            found.map_or(script.len(), |found| index + found + past)
        };
        let (end, kind) = match bytes[index] {
            b'\n' if !pending.is_empty() => {
                for (opener, tag) in pending.drain(..) {
                    if index >= script.len() {
                        break;
                    }
                    let end = heredoc_body_end(script, index, tag);
                    pieces.push(Carried {
                        start: index,
                        end,
                        kind: Kind::Heredoc(opener),
                    });
                    index = end;
                }
                continue;
            }
            b'\\' => (past_escape(script, index), Kind::Escape),
            b'$' if rest.starts_with("$'") => {
                let mut end = index + 2;
                while end < script.len() && bytes[end] != b'\'' {
                    end = if bytes[end] == b'\\' {
                        past_escape(script, end)
                    } else {
                        end + 1
                    };
                }
                ((end + 1).min(script.len()), Kind::Text)
            }
            b'\'' => (to(rest[1..].find('\'').map(|at| at + 1), 1), Kind::Text),
            b'"' => (double_quote_end(script, index), Kind::Text),
            b'#' if word_start => (to(rest.find('\n'), 0), Kind::Text),
            // A here-string, not a heredoc whose tag starts after its second `<`.
            b'<' if rest.starts_with("<<<") => {
                index += 3;
                word_start = false;
                continue;
            }
            _ => {
                if let Some((end, tag)) = heredoc_opener(script, index) {
                    pending.push((index, tag));
                    index = end;
                    word_start = false;
                } else {
                    word_start = rest.starts_with(|c: char| {
                        c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(')
                    });
                    index += width(script, index);
                }
                continue;
            }
        };
        pieces.push(Carried {
            start: index,
            end,
            kind,
        });
        index = end;
        word_start = false;
    }
    pieces
}

fn replace_carried(
    script: &str,
    pieces: &[Carried],
    mut replace: impl FnMut(&Carried, &mut String),
) -> String {
    let mut result = String::with_capacity(script.len());
    let mut index = 0;
    for piece in pieces {
        result.push_str(&script[index..piece.start]);
        replace(piece, &mut result);
        index = piece.end;
    }
    result.push_str(&script[index..]);
    result
}

/// The commands a script runs, without the text it carries.
fn code_of(script: &str) -> String {
    replace_carried(script, &carried_text(script), |piece, out| {
        match piece.kind {
            Kind::Escape => out.push_str(&script[piece.start..piece.end]),
            Kind::Text => out.push_str("''"),
            Kind::Heredoc(_) => {}
        }
    })
}

/// A script split at the command separators in its code, leaving carried text intact and keeping
/// each heredoc body with the segment that opened it.
fn segments(script: &str) -> Vec<String> {
    let pieces = carried_text(script);
    let masked = replace_carried(script, &pieces, |piece, out| {
        out.extend(std::iter::repeat_n('_', piece.end - piece.start));
    });
    let heredocs: Vec<(usize, &Carried)> = pieces
        .iter()
        .filter_map(|piece| match piece.kind {
            Kind::Heredoc(opener) => Some((opener, piece)),
            _ => None,
        })
        .collect();
    let slice = |from: usize, to: usize| {
        let mut text = String::new();
        let mut at = from;
        for (_, body) in &heredocs {
            if (from..to).contains(&body.start) {
                text.push_str(&script[at..body.start]);
                at = body.end;
            }
        }
        text.push_str(script.get(at..to).unwrap_or_default());
        for (opener, body) in &heredocs {
            if (from..to).contains(opener) {
                text.push_str(&script[body.start..body.end]);
            }
        }
        text
    };
    let mut parts = Vec::new();
    let mut start = 0;
    for separator in SEPARATOR.find_iter(&masked) {
        parts.push(slice(start, separator.start()));
        start = separator.end();
    }
    parts.push(slice(start, script.len()));
    parts
}

/// Whether a command pushes, directly or through a stack tool, which can start checks on a linked
/// pull request.
pub(super) fn pushes(input: &str) -> bool {
    PUSH_RUN.commands(&code_of(&script_of(input))) > 0
}

/// Whether `text` names pull request `number` as a word or in an address.
fn names(text: &str, number: u64) -> bool {
    let number = number.to_string();
    text.match_indices(&number).any(|(at, _)| {
        text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || matches!(c, '#' | '/' | '=' | '(' | '"' | '\''))
            && text[at + number.len()..].chars().next().is_none_or(|c| {
                c.is_whitespace() || matches!(c, ')' | ';' | '&' | '|' | '/' | '"' | '\'')
            })
    })
}

/// The pull requests a shell command opened: URLs on lines of their own in the output of a command
/// that runs `gh pr create`. One the command also names, as `gh pr view 12` does, existed before it
/// ran. More URLs than create commands means something else printed some, such as `gh pr list`, so
/// none are taken.
pub(super) fn created(input: &str, output: &str) -> Vec<(PullRef, String)> {
    if !CREATE.is_match(input) {
        return Vec::new();
    }
    let script = script_of(input);
    let code = code_of(&script);
    let creates = CREATE_RUN.commands(&code);
    if creates == 0 {
        return Vec::new();
    }
    let mut others = String::new();
    let mut start = 0;
    let ends = SEPARATOR.find_iter(&code).map(|at| (at.start(), at.end()));
    for (end, next) in ends.chain([(code.len(), code.len())]) {
        let part = &code[start..end];
        if CREATE_RUN.commands(part) == 0 {
            others.push_str(part);
            others.push('\n');
        }
        start = next;
    }
    if LISTS.is_match(&others) {
        return Vec::new();
    }
    let other_script = segments(&script)
        .into_iter()
        .filter(|segment| CREATE_RUN.commands(&code_of(segment)) == 0)
        .collect::<Vec<_>>()
        .join("\n");
    let mut created: IndexMap<PullRef, String> = IndexMap::new();
    for line in output.split(['\n', '\r']) {
        let url = line.trim_matches([' ', '\t']);
        let is_url = url.starts_with("https://") || url.starts_with("http://");
        if !is_url || url.contains(char::is_whitespace) {
            continue;
        }
        // Quoted text in the other commands counts, as in `printf '.../pull/12'`.
        if let Some(pull) = PullRef::from_url(url)
            && !names(&other_script, pull.number)
        {
            created.insert(pull, url.to_owned());
        }
    }
    if created.len() > creates {
        return Vec::new();
    }
    created.into_iter().collect()
}

/// Which pull requests a merge or close command means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Closed {
    /// It names none, as a bare `gh pr merge` on the checked-out branch does.
    Any,
    Numbers(BTreeSet<u64>),
}

impl Closed {
    pub(super) fn covers(&self, number: u64) -> bool {
        match self {
            Self::Any => true,
            Self::Numbers(numbers) => numbers.contains(&number),
        }
    }
}

/// The pull requests `input` merges or closes, or `None` for any other command.
pub(super) fn closed(input: &str) -> Option<Closed> {
    if !CLOSE.is_match(input) {
        return None;
    }
    let script = CLOSE_WRAPPER.captures(input).and_then(|found| found.get(1));
    let command = script.map_or_else(
        || input.to_owned(),
        |script| {
            Words::new(script.as_str())
                .map(|word| match word.text {
                    Text::Double(text) => double_quoted(text),
                    Text::Single(text) => text.to_owned(),
                    Text::Bare(_) => String::new(),
                })
                .collect()
        },
    );
    let mut named = BTreeSet::new();
    for found in CLOSE.find_iter(&command) {
        let args = &command[found.start()..];
        let args = &args[..args.find([';', '&', '|', '\n']).unwrap_or(args.len())];
        let Some(number) = target(args) else {
            return Some(Closed::Any);
        };
        named.insert(number);
    }
    Some(if named.is_empty() {
        Closed::Any
    } else {
        Closed::Numbers(named)
    })
}

/// The one pull request a merge or close command takes; any later number is option text.
fn target(args: &str) -> Option<u64> {
    let mut end = None;
    for word in Words::new(args) {
        // The tail of a word such as `"Fix for "19` is not a whole word.
        let continues = end == Some(word.start);
        end = Some(word.end);
        if continues {
            continue;
        }
        let text = match word.text {
            Text::Double(text) | Text::Single(text) => text.to_owned(),
            Text::Bare(text) => {
                // A comment ends the command.
                if let Some(rest) = text.strip_prefix('#')
                    && (rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()))
                {
                    return None;
                }
                bare(text)
            }
        };
        if let Some(found) = NAMED.captures(&text) {
            return found.get(1).or(found.get(2))?.as_str().parse().ok();
        }
    }
    None
}

/// A bare word as the shell passes it on.
fn bare(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            '"' | '\'' => {}
            c => out.push(c),
        }
    }
    out
}

enum Text<'a> {
    Double(&'a str),
    Single(&'a str),
    Bare(&'a str),
}

struct Word<'a> {
    start: usize,
    end: usize,
    text: Text<'a>,
}

struct Words<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Words<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }
}

impl<'a> Iterator for Words<'a> {
    type Item = Word<'a>;

    fn next(&mut self) -> Option<Word<'a>> {
        let found = WORD.captures_at(self.text, self.at)?;
        let whole = found.get(0)?;
        let mut end = whole.end();
        let text = if let Some(double) = found.get(1) {
            Text::Double(double.as_str())
        } else if let Some(single) = found.get(2) {
            Text::Single(single.as_str())
        } else {
            // A quote right after `=` stays in the word, so `--subject="20"` names none, while the
            // wrapper's closing quote in `-lc "gh pr merge 19" > "log"` still ends the word `19`.
            if whole.as_str().ends_with('=')
                && let Some(quoted) = CLOSED_QUOTE.captures(&self.text[end..])
            {
                end += quoted.get(0).map_or(0, |quoted| quoted.len());
            }
            Text::Bare(&self.text[whole.start()..end])
        };
        // An empty match would never move on.
        self.at = end.max(self.at + 1);
        Some(Word {
            start: whole.start(),
            end,
            text,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PULL: &str = "https://github.com/owner/repository/pull/";

    fn numbers(input: &str, output: &str) -> Vec<u64> {
        created(input, output)
            .into_iter()
            .map(|(pull, _)| pull.number)
            .collect()
    }

    #[test]
    fn links_what_a_command_created() {
        let one = format!("{PULL}124\n");
        let two = format!("{PULL}120\n{PULL}124");
        assert_eq!(
            numbers(
                r#"gh pr create --base main --head feature --title "fix: 7 things" --body-file /tmp/body.md"#,
                &one
            ),
            [124]
        );
        // Codex's shell, after a push that prints another address.
        let pushed = format!(
            "remote: Create a pull request for 'feature' on GitHub by visiting:\nremote:      https://github.com/owner/repository/pull/new/feature\n{PULL}124"
        );
        assert_eq!(
            numbers(
                r#"/bin/zsh -lc "git push -u origin feature 2>&1 | tail -2 && gh pr create --fill""#,
                &pushed
            ),
            [124]
        );
        // An older one read in the same command.
        assert_eq!(
            numbers(
                "gh pr view 120 --json url --jq .url && gh pr create --fill",
                &two
            ),
            [124]
        );
        // A quoted heredoc body with a lone quote that mentions a listing command.
        assert_eq!(
            numbers(
                "gh pr create --title \"x\" --body \"$(cat <<'EOF'\nA 5\" margin; see gh pr status\nuses gh api\nEOF\n)\"",
                &format!("{PULL}42")
            ),
            [42]
        );
        // A read, and more addresses than create commands.
        assert!(numbers("gh pr view 124 --json url --jq .url", &one).is_empty());
        assert!(
            numbers(
                "gh pr view --json url --jq .url && gh pr create --fill",
                &two
            )
            .is_empty()
        );
        // Text, a listing beside it, and another word.
        assert!(numbers(r#"echo "gh pr create""#, &one).is_empty());
        assert!(numbers("gh pr list; gh pr create --fill", &one).is_empty());
        assert!(numbers("gh pr create#x", &one).is_empty());
        // The heredoc body belongs to the command that opened it.
        assert_eq!(
            numbers(
                "cat <<EOF > note && FOO='a b' timeout 60 gh pr create --body-file note\nnothing yet\nEOF",
                &one
            ),
            [124]
        );
        assert!(
            numbers(
                "cat <<EOF > note && gh pr create --body-file note\nafter #124\nEOF",
                &one
            )
            .is_empty()
        );
    }

    #[test]
    fn finds_pushes() {
        for input in [
            "git push",
            "cat <<'EOF' > /tmp/msg && git push\nmsg\nEOF",
            "cd app && git -C . push --force-with-lease",
            r#"/bin/zsh -lc "gh stack submit --auto""#,
            "if true; then git push; fi",
        ] {
            assert!(pushes(input), "{input}");
        }
        for input in [
            "git status && echo 'then git push'",
            "cat <<EOF\ngit push\nEOF",
            "# git push",
            "git push-notes",
            "echo $'it\\'s; git push'",
        ] {
            assert!(!pushes(input), "{input}");
        }
    }

    #[test]
    fn reads_which_pull_request_a_command_closes() {
        let only = |numbers: &[u64]| Some(Closed::Numbers(numbers.iter().copied().collect()));
        for (input, expected) in [
            ("gh pr merge 19 --squash", only(&[19])),
            (r#"/bin/zsh -lc "gh pr merge 19""#, only(&[19])),
            (
                "gh pr close https://github.com/o/r/pull/19 && gh pr merge 20",
                only(&[19, 20]),
            ),
            ("gh pr merge --squash", Some(Closed::Any)),
            (
                r##"gh pr merge --body "Closes #19 because it's done""##,
                Some(Closed::Any),
            ),
            (r#"gh pr merge --body "Fix for "19 42"#, only(&[42])),
            (
                r##"gh pr merge --subject "Revert \"#19 fix\": don't panic" 42"##,
                only(&[42]),
            ),
            (r#"gh pr merge --subject="20" --squash"#, Some(Closed::Any)),
            ("gh pr merge --squash # 19", Some(Closed::Any)),
            (
                r#"cd x && /bin/zsh -lc "gh pr merge 19" > "log""#,
                only(&[19]),
            ),
            ("gh stack merge", Some(Closed::Any)),
            ("gh pr view 19", None),
        ] {
            assert_eq!(closed(input), expected, "{input}");
        }
    }
}
