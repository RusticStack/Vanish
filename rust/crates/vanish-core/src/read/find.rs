//! Find in one thread: how often a phrase stands in the text a chat shows, where, and the one the
//! reader is at.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use vanish_contracts::{
    OrchestrationV2SearchThreadInput as Input, OrchestrationV2SearchThreadResult as Output,
    OrchestrationV2SearchThreadResultNavigationItem as Navigation,
    OrchestrationV2ThreadFindMatch as Match, OrchestrationV2TurnItem as TurnItem,
    OrchestrationV2UserInputQuestion as Question, RunId, ThreadId,
    UserInputAttachmentAnswerPayload as Answers,
};
use vanish_db::rusqlite::Connection;

use super::timeline;
use crate::model::Error;
use crate::store::reads;

/// Entries with a match that one answer names.
const NAVIGATION: usize = 17;

// ---------------------------------------------------------------------------------------------
// What a message shows

/// A reply that ends in Codex's question block, without the block's first and last line.
fn without_question_fences(text: &str) -> std::borrow::Cow<'_, str> {
    const OPENER: &str = ":::question_for_user";
    let trimmed = text.trim_end();
    let Some(body) = trimmed.strip_suffix("\n:::") else {
        return text.into();
    };
    let Some(at) = body.rfind(OPENER) else {
        return text.into();
    };
    if at > 0 && !body[..at].ends_with('\n') {
        return text.into();
    }
    let rest = &body[at + OPENER.len()..];
    let Some(line) = rest.find('\n') else {
        return text.into();
    };
    let arguments = rest[..line].trim();
    let fenced = !arguments.is_empty() && !(arguments.starts_with('{') && arguments.ends_with('}'));
    if fenced || rest[line..].contains("\n:::") {
        return text.into();
    }
    format!("{}{}", &body[..at], &rest[line..]).into()
}

fn without_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// An absolute file path in prose, with what stands before it.
static BARE_PATH: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r#"(^|[\s(])(?:/|[A-Za-z]:[\\/])(?:[^\s()<>"'`\\/]+[\\/])+([^\s()<>"'`\\/]*\.[A-Za-z0-9]{1,8}(?::\d+){0,2})"#)
        .ok()
});

/// A chat shows such a path as a chip with the file's name.
fn as_chips(text: &str) -> std::borrow::Cow<'_, str> {
    match BARE_PATH.as_ref() {
        Some(path) => path.replace_all(text, "$1$2"),
        None => text.into(),
    }
}

struct Segments {
    done: Vec<String>,
    text: String,
}

impl Segments {
    fn flush(&mut self) {
        if !self.text.trim().is_empty() {
            self.done.push(std::mem::take(&mut self.text));
        }
        self.text.clear();
    }
}

/// The text of each block of `markdown`. A user's message keeps its line breaks and shows HTML as
/// typed.
fn markdown_segments(markdown: &str, user: bool, out: &mut Vec<String>) {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES;
    let mut segments = Segments {
        done: std::mem::take(out),
        text: String::new(),
    };
    let mut images = 0u32;
    let mut in_code = false;
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Start(Tag::CodeBlock(_)) => {
                segments.flush();
                in_code = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                segments.flush();
                in_code = false;
            }
            Event::Start(Tag::Image { .. }) => images += 1,
            Event::End(TagEnd::Image) => images = images.saturating_sub(1),
            // Inline wrappers do not split a phrase.
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. })
            | Event::End(
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link,
            ) => {}
            Event::Start(_) | Event::End(_) | Event::HardBreak | Event::Rule => segments.flush(),
            Event::Text(text) if images == 0 && !in_code => {
                segments.text.push_str(&as_chips(&text))
            }
            Event::Text(text) | Event::Code(text) if images == 0 => segments.text.push_str(&text),
            Event::SoftBreak => {
                if user {
                    segments.flush();
                } else {
                    segments.text.push(' ');
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                if user {
                    segments.text.push_str(&html);
                } else if html.trim_start().starts_with("<br") {
                    segments.flush();
                } else {
                    segments.text.push_str(&without_tags(&html));
                }
            }
            _ => {}
        }
    }
    segments.flush();
    *out = segments.done;
}

const BOOTSTRAP_PROMPT: &str = "[User attached one or more files without additional text. \
                                Respond using the conversation context and the attached files.]";

fn user_segments(text: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let plain = text
        .get(..11)
        .filter(|head| head.eq_ignore_ascii_case("ultrathink:"))
        .map_or(text, |_| text[11..].trim_start());
    // The prompt sent for bare attachments is not shown.
    if plain != BOOTSTRAP_PROMPT {
        markdown_segments(text, true, &mut segments);
    }
    segments
}

fn assistant_segments(text: &str, streaming: bool) -> Vec<String> {
    let text = if !streaming && text.trim().is_empty() {
        "(empty response)"
    } else {
        text
    };
    let mut segments = Vec::new();
    markdown_segments(&without_question_fences(text), false, &mut segments);
    segments
}

/// A plan shows its first heading as the title of its card, and the rest below.
fn plan_segments(markdown: &str) -> Vec<String> {
    let mut title = None;
    let mut body = markdown.trim_start_matches('\u{feff}').trim();
    if body.starts_with('#') {
        let (line, rest) = body.split_once('\n').unwrap_or((body, ""));
        let mut heading = Vec::new();
        markdown_segments(line, false, &mut heading);
        title = heading
            .into_iter()
            .next()
            .map(|text| text.trim().to_owned());
        body = rest;
    }
    let mut segments = vec![title.unwrap_or_else(|| "Proposed plan".to_owned())];
    markdown_segments(body, false, &mut segments);
    segments
}

fn answer_text(value: &serde_json::Value, question: Option<&Question>) -> String {
    match value {
        serde_json::Value::String(text) => question
            .and_then(|q| {
                q.options
                    .iter()
                    .find(|option| option.value.as_deref() == Some(text.as_str()))
            })
            .map_or_else(|| text.clone(), |option| option.label.clone()),
        serde_json::Value::Array(values) => values
            .iter()
            .map(|value| answer_text(value, question))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        serde_json::Value::Object(nested) => nested
            .get("answers")
            .map_or_else(String::new, |value| answer_text(value, question)),
        _ => String::new(),
    }
}

/// What an answered question card shows.
fn card_segments(answers: &Answers, questions: &[Question], none_selected: &str) -> Vec<String> {
    let mut ids: Vec<&str> = Vec::new();
    let mut seen = HashSet::new();
    let texts = answers
        .question_text_by_id
        .iter()
        .flatten()
        .map(|(id, _)| id);
    for id in texts
        .chain(answers.answers.keys())
        .chain(answers.attachments_by_question_id.keys())
    {
        if seen.insert(id.as_str()) {
            ids.push(id);
        }
    }
    let mut segments = Vec::new();
    for id in ids {
        let question = questions.iter().find(|q| q.id == id);
        if let Some(text) = answers.question_text_by_id.as_ref().and_then(|t| t.get(id))
            && !text.is_empty()
        {
            segments.push(text.clone());
        }
        let value = answers.answers.get(id);
        let none = question
            .is_some_and(|q| q.multi_select == Some(true) && q.required != Some(true))
            && value.and_then(|v| v.as_array()).is_some_and(Vec::is_empty);
        let text = if none {
            none_selected.to_owned()
        } else {
            value.map_or_else(String::new, |value| answer_text(value, question))
        };
        if !text.is_empty() {
            segments.push(text);
        }
    }
    segments
}

static RESUME_QUESTION: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^This session is (\d+h \d+m|\d+m) old and uses \d{1,3}(?:,\d{3})* tokens\. Compact it before continuing\?$")
        .ok()
});

/// The card that asked to compact a resumed Claude session, and was told to.
fn asked_to_compact(answers: &Answers) -> bool {
    answers.answers.iter().any(|(id, answer)| {
        let question = answers
            .question_text_by_id
            .as_ref()
            .and_then(|texts| texts.get(id))
            .unwrap_or(id);
        let chosen = |value: &serde_json::Value| value.as_str() == Some("Compact and continue");
        RESUME_QUESTION
            .as_ref()
            .is_some_and(|pattern| pattern.is_match(question))
            && (chosen(answer) || answer.as_array().is_some_and(|all| all.iter().any(chosen)))
    })
}

// ---------------------------------------------------------------------------------------------
// Matching

/// Text as find compares it: lower case, straight quotes, accents apart from their letters.
fn fold(text: &str) -> Vec<char> {
    if text.is_ascii() {
        return text
            .bytes()
            .map(|b| b.to_ascii_lowercase() as char)
            .collect();
    }
    text.chars()
        .flat_map(|c| if c == 'İ' { 'i' } else { c }.to_lowercase())
        .map(|c| match c {
            'ς' => 'σ',
            '‘' | '’' => '\'',
            '“' | '”' => '"',
            c => c,
        })
        .nfd()
        .collect()
}

/// The query folded, with every run of white space as one blank.
fn needle(query: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for c in fold(query) {
        if c.is_whitespace() {
            if out.last() != Some(&' ') {
                out.push(' ');
            }
        } else if !(c == '\u{307}' && out.last() == Some(&'i')) {
            out.push(c);
        }
    }
    out
}

/// Where the needle ends if it starts at `start`.
fn matches_at(text: &[char], start: usize, needle: &[char]) -> Option<usize> {
    let mut at = start;
    for &wanted in needle {
        if wanted == ' ' {
            let blank = text[at..].iter().take_while(|c| c.is_whitespace()).count();
            if blank == 0 {
                return None;
            }
            at += blank;
            continue;
        }
        if text.get(at) != Some(&wanted) {
            return None;
        }
        at += 1;
        // A plain `i` finds a dotted capital that was typed as two characters.
        if wanted == 'i' && text.get(at) == Some(&'\u{307}') {
            at += 1;
        }
    }
    Some(at)
}

/// The next character belongs to the last letter of the match.
fn splits_character(text: &[char], end: usize) -> bool {
    let Some(&next) = text.get(end) else {
        return false;
    };
    if next < '\u{300}' {
        return false;
    }
    let jamo = |c: char| matches!(c, '\u{1160}'..='\u{11ff}' | '\u{d7b0}'..='\u{d7ff}');
    let mut start = end - 1;
    while start > 0 && (is_combining_mark(text[start]) || jamo(text[start])) {
        start -= 1;
    }
    let cluster = text[start..end].iter().copied();
    let before = cluster.clone().nfc().count();
    cluster.chain([next]).nfc().count() < before + 1
}

/// The start and end of each match, none overlapping.
fn occurrences(text: &[char], needle: &[char]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let Some(&first) = needle.first() else {
        return found;
    };
    let mut at = 0;
    while at < text.len() {
        let starts = if first == ' ' {
            text[at].is_whitespace() && (at == 0 || !text[at - 1].is_whitespace())
        } else {
            text[at] == first
        };
        match starts.then(|| matches_at(text, at, needle)).flatten() {
            Some(end) if !splits_character(text, end) => {
                found.push((at, end));
                at = end;
            }
            _ => at += 1,
        }
    }
    found
}

/// How many letters and digits two texts share walking away from a match, skipping the rest.
fn shared(a: impl Iterator<Item = char>, b: impl Iterator<Item = char>) -> usize {
    let a = a.filter(|c| c.is_alphanumeric());
    let b = b.filter(|c| c.is_alphanumeric());
    a.zip(b).take_while(|(a, b)| a == b).count()
}

/// Which of a message's matches a search snippet shows. The snippet is cut from the source, which
/// differs from the shown text, so the match sharing the most letters on both sides is it.
fn near_occurrence(segments: &[String], needle: &[char], before: &str, after: &str) -> usize {
    let (before, after) = (fold(before), fold(after));
    let mut whole: Vec<char> = Vec::new();
    let mut best = (0, 0);
    let mut occurrence = 0;
    let mut matches = Vec::new();
    for segment in segments {
        if !whole.is_empty() {
            whole.push('\n');
        }
        let base = whole.len();
        let folded = fold(segment);
        matches.extend(
            occurrences(&folded, needle)
                .into_iter()
                .map(|(start, end)| (base + start, base + end)),
        );
        whole.extend(folded);
    }
    for (start, end) in matches {
        let score = shared(
            before.iter().rev().copied(),
            whole[..start].iter().rev().copied(),
        ) + shared(after.iter().copied(), whole[end..].iter().copied());
        if score > best.1 {
            best = (occurrence, score);
        }
        occurrence += 1;
    }
    best.0
}

// ---------------------------------------------------------------------------------------------
// The thread

struct Document {
    entry: String,
    run: Option<RunId>,
    segments: Vec<String>,
    count: usize,
}

pub(crate) fn search_thread(conn: &Connection, input: &Input) -> Result<Output, Error> {
    let not_found = || Error::ThreadNotFound {
        thread_id: input.thread_id.clone(),
    };
    let thread = reads::thread(conn, &input.thread_id)?.ok_or_else(not_found)?;
    if thread.deleted_at.is_some() {
        return Err(not_found());
    }
    let entries = timeline::entries(conn, &thread, &mut HashSet::new())?;
    let threads: HashSet<&ThreadId> = entries.iter().map(|e| &e.thread).collect();
    let mut sequence = reads::latest_sequence(conn, Some(&input.thread_id))?;
    for source in threads {
        sequence = sequence.max(reads::latest_sequence(conn, Some(source))?);
    }
    let compacted: HashSet<&str> = entries
        .iter()
        .filter(|e| e.kind == "compaction")
        .filter_map(|e| e.run())
        .collect();
    let none_selected = input
        .none_selected_label
        .as_deref()
        .unwrap_or("None selected");
    // A question's answer sent during its run is part of the card, not a message of its own.
    let mut folded_answers: HashMap<String, Option<RunId>> = HashMap::new();
    let mut shown: Vec<(Document, bool)> = Vec::new();
    let mut body = conn.prepare_cached("SELECT body FROM items WHERE id = ?1")?;
    for entry in &entries {
        if !matches!(
            entry.kind.as_str(),
            "user_message" | "assistant_message" | "proposed_plan" | "user_input_request"
        ) {
            continue;
        }
        let item: TurnItem = match &entry.marker {
            Some(marker) => (**marker).clone(),
            None => {
                let text: String = body.query_row([entry.id.as_str()], |row| row.get(0))?;
                crate::store::decode("turn item", &text)?
            }
        };
        let mut user = false;
        let (entry_id, run, segments) = match item {
            TurnItem::UserMessage(item) => {
                user = true;
                (
                    item.message_id.as_str().to_owned(),
                    item.run_id,
                    user_segments(&item.text),
                )
            }
            TurnItem::AssistantMessage(item) => (
                item.message_id.as_str().to_owned(),
                item.run_id,
                assistant_segments(&item.text, item.streaming),
            ),
            TurnItem::ProposedPlan(item) => (
                item.id.as_str().to_owned(),
                item.run_id,
                plan_segments(&item.markdown),
            ),
            TurnItem::UserInputRequest(item) => {
                let Some(answers) = &item.question_answer else {
                    continue;
                };
                folded_answers.insert(
                    format!("async-answer:{}", answers.request_id),
                    item.run_id.clone(),
                );
                let replaced = asked_to_compact(answers)
                    && item
                        .run_id
                        .as_ref()
                        .is_some_and(|run| compacted.contains(run.as_str()));
                if replaced {
                    continue;
                }
                let segments = card_segments(answers, &item.questions, none_selected);
                (item.id.as_str().to_owned(), item.run_id, segments)
            }
            _ => continue,
        };
        shown.push((
            Document {
                entry: entry_id,
                run,
                segments,
                count: 0,
            },
            user,
        ));
    }
    drop(body);
    let needle = needle(&input.query);
    let documents: Vec<Document> = shown
        .into_iter()
        .filter(|(document, user)| {
            !(*user && folded_answers.get(&document.entry) == Some(&document.run))
        })
        .map(|(mut document, _)| {
            document.count = document
                .segments
                .iter()
                .map(|segment| occurrences(&fold(segment), &needle).len())
                .sum();
            document
        })
        .collect();
    Ok(select(input, &needle, &documents, sequence))
}

fn select(input: &Input, needle: &[char], documents: &[Document], sequence: u64) -> Output {
    let total: usize = documents.iter().map(|d| d.count).sum();
    let as_index = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
    let mut requested = input.index.map_or(0, as_index);
    if input.index.is_none()
        && let Some(start) = &input.start
        && let Some(at) = documents.iter().position(|d| d.entry == start.entry_id)
    {
        let occurrence = match &start.near {
            Some(near) => {
                near_occurrence(&documents[at].segments, needle, &near.before, &near.after)
            }
            None => as_index(start.occurrence),
        };
        let before: usize = documents[..at].iter().map(|d| d.count).sum();
        requested = before.saturating_add(occurrence.min(documents[at].count));
        if requested >= total {
            requested = 0;
        }
    }
    let active = if input.index.is_none() && total > 0 {
        let total = i64::try_from(total).unwrap_or(i64::MAX);
        let at = i64::try_from(requested).unwrap_or(i64::MAX);
        let moved = at
            .saturating_add(input.offset.unwrap_or(0))
            .rem_euclid(total);
        usize::try_from(moved).unwrap_or(0)
    } else {
        requested.min(total.saturating_sub(1))
    };
    let mut left = active;
    let mut selected = None;
    for document in documents {
        if left < document.count {
            selected = Some(document);
            break;
        }
        left -= document.count;
    }
    let mut entries = Vec::new();
    let mut start_index = 0;
    let mut selected_entry = 0;
    for document in documents.iter().filter(|d| d.count > 0) {
        if selected.is_some_and(|s| s.entry == document.entry) {
            selected_entry = entries.len();
        }
        entries.push(Navigation {
            entry_id: document.entry.clone(),
            run_id: document.run.clone(),
            count: document.count as u64,
            start_index,
        });
        start_index += document.count as u64;
    }
    if entries.len() > NAVIGATION {
        // The entries around the selected one, as a ring.
        let from = (selected_entry + entries.len() - NAVIGATION / 2) % entries.len();
        entries = (0..NAVIGATION)
            .map(|i| entries[(from + i) % entries.len()].clone())
            .collect();
    }
    Output {
        complete: None,
        snapshot_sequence: sequence,
        total_matches: total as u64,
        active_index: active as u64,
        r#match: selected.map(|document| Match {
            entry_id: document.entry.clone(),
            run_id: document.run.clone(),
            occurrence: left as u64,
        }),
        navigation: Some(entries),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(text: &str, query: &str) -> usize {
        occurrences(&fold(text), &needle(query)).len()
    }

    #[test]
    fn folds_case_quotes_accents_and_white_space() {
        assert_eq!(count("It’s “Fine”, ΟΔΟΣ οδός", "it's \"fine\""), 1);
        assert_eq!(count("one\n  two", "one two"), 1);
        assert_eq!(count("cafe\u{301} café", "café"), 2);
        // A letter does not match the start of an accented one.
        assert_eq!(count("café", "cafe"), 0);
        assert_eq!(count("하한", "하"), 1);
        assert_eq!(count("İstanbul", "istanbul"), 1);
        assert_eq!(count("aaaa", "aa"), 2);
    }

    #[test]
    fn markdown_is_searched_as_it_is_shown() {
        let segments = assistant_segments(
            "# A **bold** [link](u)\n\n- one\n- `two_three`\nfour",
            false,
        );
        assert_eq!(segments, ["A bold link", "one", "two_three four"]);
        assert_eq!(user_segments("a\nb <x>"), ["a", "b <x>"]);
        assert_eq!(
            user_segments("Read /tmp/a_b/package.json now"),
            ["Read package.json now"]
        );
        assert_eq!(plan_segments("# Title\n\nBody"), ["Title", "Body"]);
    }
}
