//! The words for states, results and questions.

use serde_json::Value;
use vanish_contracts::{
    DateTimeUtc, WorkflowQuestion, WorkflowRun, WorkflowRunStatus as Status, WorkflowRunSubject,
};

/// What a state means for the person who looks at it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    /// It waits for them.
    Input,
    Failed,
    Working,
    #[default]
    Quiet,
    Done,
}

/// Epoch milliseconds of a time in the protocol; 0 when it does not read as one.
pub(super) fn millis(text: &str) -> i64 {
    DateTimeUtc::parse(text).map_or(0, DateTimeUtc::epoch_millis)
}

/// A name and what it is, of something a step left behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fact {
    pub label: Option<String>,
    pub value: String,
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A result as lines a person can read: a sentence, or the members of an object.
pub(super) fn facts(result: Option<&Value>) -> Vec<Fact> {
    match result {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(members)) => members
            .iter()
            .map(|(label, value)| Fact {
                label: Some(label.clone()),
                value: plain(value),
            })
            .collect(),
        Some(other) => vec![Fact {
            label: None,
            value: plain(other),
        }],
    }
}

impl Fact {
    pub(super) fn line(&self) -> String {
        match &self.label {
            Some(label) => format!("{label}: {}", self.value),
            None => self.value.clone(),
        }
    }
}

pub(super) fn first_line(text: &str) -> &str {
    text.trim().lines().next().unwrap_or_default().trim_end()
}

/// The longest fact shown of an agent's result, how many, and the length from which a text is
/// the agent talking.
const FACT_CHARS: usize = 48;
const FACTS: usize = 6;
const PROSE_CHARS: usize = 80;

fn short(value: &Value) -> Option<String> {
    let text = match value {
        Value::Bool(yes) => (if *yes { "yes" } else { "no" }).to_owned(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.trim().to_owned(),
        Value::Array(parts) if (1..=4).contains(&parts.len()) => parts
            .iter()
            .map(short)
            .collect::<Option<Vec<_>>>()?
            .join(", "),
        _ => return None,
    };
    let fits = !text.is_empty() && !text.contains('\n') && text.chars().count() <= FACT_CHARS;
    fits.then_some(text)
}

/// `failingTests` and `failing_tests` as "failing tests".
fn spelled(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    let mut lower = false;
    for c in key.chars() {
        if matches!(c, '_' | '-') {
            out.push(' ');
        } else {
            if c.is_uppercase() && lower {
                out.push(' ');
            }
            out.extend(c.to_lowercase());
        }
        lower = c.is_lowercase() || c.is_numeric();
    }
    out
}

/// What an agent said, and the short facts of its result. Without closing words the longest
/// piece of prose in the result stands in for them.
pub(super) fn agent_said(
    result: Option<&Value>,
    said: Option<&str>,
) -> (Option<String>, Vec<Fact>) {
    let kept = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    let said = said.and_then(kept);
    match result {
        Some(Value::String(text)) => (said.or_else(|| kept(text)), Vec::new()),
        Some(Value::Object(members)) => {
            let prose = || {
                members
                    .values()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|text| text.chars().count() >= PROSE_CHARS)
                    .max_by_key(|text| text.len())
                    .map(str::to_owned)
            };
            let facts = members
                .iter()
                .filter_map(|(key, value)| {
                    Some(Fact {
                        label: Some(spelled(key)),
                        value: short(value)?,
                    })
                })
                .take(FACTS)
                .collect();
            (said.or_else(prose), facts)
        }
        _ => (said, Vec::new()),
    }
}

/// The first paragraphs of a long text in Markdown, up to a length; None when all of it fits.
pub(super) fn beginning(text: &str, chars: usize) -> Option<String> {
    let length = |text: &str| text.chars().count();
    if length(text) <= chars {
        return None;
    }
    // A blank line inside a block of code does not end a paragraph.
    let mut fence: Option<&str> = None;
    let mut ends = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let bare = line.trim();
        let marks = |mark: char| bare.len() - bare.trim_start_matches(mark).len();
        let run = marks('`').max(marks('~'));
        match fence {
            Some(open) if bare.starts_with(open) && bare.len() == run => fence = None,
            None if run >= 3 => fence = bare.get(..run),
            None if bare.is_empty() => ends.push(at),
            _ => {}
        }
        at += line.len();
    }
    let kept = ends
        .into_iter()
        .filter_map(|end| text.get(..end))
        .take_while(|start| length(start) <= chars)
        .last()
        .map(str::trim_end)
        .filter(|start| !start.is_empty());
    if let Some(kept) = kept {
        return Some(kept.to_owned());
    }
    let cut: String = text.chars().take(chars).collect();
    let word = cut.rfind(char::is_whitespace).and_then(|at| cut.get(..at));
    Some(format!("{}…", word.unwrap_or(&cut).trim_end()))
}

/// The first sentence of a text in Markdown, without its marks: for a line in a list.
#[must_use]
pub fn preview(markdown: &str) -> String {
    let mut fenced = false;
    let line = markdown
        .lines()
        .map(str::trim)
        .find(|line| {
            if line.starts_with("```") || line.starts_with("~~~") {
                fenced = !fenced;
                return false;
            }
            !fenced && !line.is_empty() && !line.starts_with('#') && !line.starts_with('|')
        })
        .unwrap_or_default();
    let mut rest = line.trim_start_matches(['>', ' ']);
    rest = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .unwrap_or(rest);
    let mut out = String::with_capacity(rest.len());
    let mut code = false;
    while let Some(c) = rest.chars().next() {
        let run = rest.len() - rest.trim_start_matches(c).len();
        let after = rest.get(run..).unwrap_or_default();
        let next = after.chars().next().unwrap_or(' ');
        let before = out.chars().next_back().unwrap_or(' ');
        if c == '`' {
            code = !code;
            rest = after;
            continue;
        }
        if !code && matches!(c, '*' | '_') {
            let opens = !before.is_alphanumeric() && before != '/' && next.is_alphanumeric();
            let opens = opens || (before == ' ' && next == '`');
            let closes = !before.is_whitespace() && before != '/' && !next.is_alphanumeric();
            if !(opens || closes && next != '/') {
                out.push_str(rest.get(..run).unwrap_or_default());
            }
            rest = after;
            continue;
        }
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
        if !code && c == ']' && rest.starts_with('(') {
            rest = rest.split_once(')').map_or("", |(_, after)| after);
        } else if code || !matches!(c, '[' | ']') {
            out.push(c);
        }
        let ends =
            matches!(c, '.' | '!' | '?') && rest.trim_start_matches(['*', '_']).starts_with(' ');
        if !code && ends {
            break;
        }
    }
    out.trim().to_owned()
}

/// One choice of a question.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    /// What picking it does.
    pub description: Option<String>,
    /// The server refuses it without a reason.
    pub needs_reason: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Link {
    pub label: String,
    pub url: String,
}

/// The chat of an agent; the server only when it is another one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agent {
    pub thread: String,
    pub environment: Option<String>,
}

/// A question a run waits on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Question {
    /// Names it among the open questions of a server.
    pub key: String,
    pub run_id: String,
    pub name: String,
    pub title: String,
    /// Markdown.
    pub body: Option<String>,
    pub choices: Vec<Choice>,
    pub links: Vec<Link>,
    /// What its workflow calls this kind of question.
    pub kind: String,
    pub asked_at: i64,
    /// The agent whose work it is about.
    pub agent: Option<Agent>,
}

pub(super) fn question_key(run_id: &str, name: &str) -> String {
    Value::from(vec![run_id, name]).to_string()
}

fn filled(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    (!text.trim().is_empty()).then(|| text.to_owned())
}

/// Reads what the workflow handed to its question. A part that is missing or has another shape
/// is left out.
pub(super) fn question(asked: &WorkflowQuestion, kind: String) -> Question {
    let request = &asked.request;
    let list = |name: &str| {
        let list = request.get(name).and_then(Value::as_array);
        list.into_iter().flatten()
    };
    let choices = list("choices")
        .filter_map(Value::as_str)
        .map(|value| {
            let detail = list("choiceDetails")
                .find(|detail| detail.get("value").and_then(Value::as_str) == Some(value));
            Choice {
                value: value.to_owned(),
                description: filled(detail.and_then(|detail| detail.get("description"))),
                needs_reason: detail.and_then(|detail| detail.get("requireReason"))
                    == Some(&Value::Bool(true)),
            }
        })
        .collect();
    let links = list("links")
        .filter_map(|link| {
            let url = link.get("url")?.as_str()?;
            Some(Link {
                label: filled(link.get("label"))?,
                url: is_web(url).then(|| url.to_owned())?,
            })
        })
        .collect();
    Question {
        key: question_key(&asked.run_id, &asked.name),
        run_id: asked.run_id.clone(),
        name: asked.name.clone(),
        title: filled(request.get("title")).unwrap_or_else(|| asked.name.clone()),
        body: filled(request.get("data").and_then(|data| data.get("body"))),
        choices,
        links,
        kind,
        asked_at: millis(&asked.asked_at),
        agent: asked.thread.as_ref().map(|thread| Agent {
            thread: thread.thread_id.clone(),
            environment: thread.environment_id.clone(),
        }),
    }
}

pub(super) fn is_web(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    rest.is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
        && !url.contains(char::is_whitespace)
}

/// A run's state in a word. `waits` says whether it has a question open, `held` whether a run
/// below it waits for a person.
pub(super) fn state(run: &WorkflowRun, waits: bool, held: bool) -> (&'static str, Tone) {
    const NEEDS_YOU: (&str, Tone) = ("Needs you", Tone::Input);
    if waits {
        return NEEDS_YOU;
    }
    match run.status {
        Status::Paused => ("Paused", Tone::Failed),
        Status::Running | Status::Waiting if held => NEEDS_YOU,
        Status::Running => ("Working", Tone::Working),
        Status::Waiting => match run.detail.as_deref().and_then(|on| on.split_once(' ')) {
            Some(("agent", _)) => ("Working", Tone::Working),
            Some(("sleep", _)) => ("Sleeping", Tone::Quiet),
            Some(("queue", _)) => ("Queued", Tone::Quiet),
            _ => ("Waiting", Tone::Quiet),
        },
        Status::Completed => ("Done", Tone::Done),
        Status::Stopped => ("Stopped", Tone::Quiet),
        Status::Skipped => ("Skipped", Tone::Quiet),
        Status::Cancelled => ("Cancelled", Tone::Quiet),
    }
}

/// What a run is at right now, or came to, in one line. `asks` is its open question.
pub(super) fn now(run: &WorkflowRun, asks: Option<&str>) -> String {
    let detail = run.detail.as_deref().unwrap_or_default().trim();
    let or = |fallback: &str| {
        let line = first_line(detail);
        (if line.is_empty() { fallback } else { line }).to_owned()
    };
    if let Some(title) = asks {
        return format!("Asks: {title}");
    }
    match run.status {
        Status::Paused => or("A step failed"),
        Status::Running => "Running its own steps".to_owned(),
        Status::Waiting => match detail.split_once(' ') {
            Some(("agent", step)) => format!("{step} is working"),
            Some(("sleep", step)) => format!("Sleeping at {step}"),
            Some(("queue", pool)) => format!("Queued for {pool}"),
            _ if detail.is_empty() => "Waiting".to_owned(),
            _ => format!("Waiting for {detail}"),
        },
        Status::Completed => facts(run.result.as_ref()).first().map_or_else(
            || "Finished".to_owned(),
            |fact| first_line(&fact.line()).to_owned(),
        ),
        Status::Stopped | Status::Skipped | Status::Cancelled => or("Ended early"),
    }
}

/// What a reference is called: `#412` on a git host, a tracker's own key, else its title or the
/// host of its address.
pub(super) fn reference_label(reference: &WorkflowRunSubject) -> String {
    let member = |name: &str| reference.address.get(name);
    match reference.kind.as_str() {
        "pullRequest" => {
            if let Some(number) = member("number").and_then(Value::as_u64) {
                return format!("#{number}");
            }
        }
        "issue" => {
            if let Some(key) = member("key").and_then(Value::as_str) {
                let number = !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit());
                return if number {
                    format!("#{key}")
                } else {
                    key.to_owned()
                };
            }
        }
        _ => {}
    }
    if !reference.title.is_empty() {
        return reference.title.clone();
    }
    let host = reference
        .url
        .as_deref()
        .and_then(|url| url.split_once("://"))
        .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
        .filter(|host| !host.is_empty());
    host.unwrap_or(&reference.kind).to_owned()
}
