//! The head of a `SKILL.md`. The vendors' programs read more than YAML allows, so that values with
//! special characters are quoted first where YAML refuses them. Replaces `skillFrontmatter.ts`.

use std::collections::HashMap;

use regex_lite::Captures;
use saphyr_parser::{Event, Parser, ScalarStyle};

use crate::regex;

regex!(LINE, r"(?m)^([\w-]+:[ \t]+)([^\r\n]*)");
regex!(COLON, r":[ \t]");
regex!(NOT_PLAIN, r#"^(?:["'\[\]{}|>&*!#%@`]|[-?:](?:[ \t]|$))"#);
regex!(VALUE, r"(?m)^([a-zA-Z_-]+:[ \t]+)(\S[^\r\n]*)");
regex!(COMMENT, r"[ \t]#");
regex!(BLOCK, r"^[|>](?:[1-9][+-]?|[+-][1-9]?)?(?:[ \t]+#.*)?$");
regex!(
    QUOTED,
    r#"^(?:"(?:[^"\\]|\\.)*"|'(?:[^']|'')*')(?:[ \t]+#.*)?$"#
);
regex!(NODE, r"^(?:#|(?:!!?\S*|[&*]\S+)(?:\s|$))");
regex!(SPECIAL, r"[{}\[\]*&#!|>%@`]|:[ \t]");
regex!(
    NOT_TEXT,
    r"^(?:~|[Nn]ull|NULL|[Tt]rue|TRUE|[Ff]alse|FALSE|[-+]?[0-9]+|0o[0-7]+|0x[0-9a-fA-F]+|[-+]?\.(?:inf|Inf|INF)|\.nan|\.NaN|\.NAN|[-+]?(?:\.[0-9]+|[0-9]+(?:\.[0-9]*)?)(?:[eE][-+]?[0-9]+)?)?$"
);

/// One value of the head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Field {
    /// Written without quotes: a number, a truth value or text.
    Plain(String),
    Quoted(String),
    /// A list or a map.
    Nested,
}

fn is_null(text: &str) -> bool {
    matches!(text, "" | "~" | "null" | "Null" | "NULL")
}

impl Field {
    /// The value as it is written, also when YAML reads a number. `Err` for a list or a map.
    pub(super) fn written(&self) -> Result<Option<&str>, ()> {
        match self {
            Self::Quoted(text) => Ok(Some(text)),
            Self::Plain(text) => Ok(Some(text.as_str()).filter(|text| !is_null(text))),
            Self::Nested => Err(()),
        }
    }

    /// The value when YAML reads it as text.
    pub(super) fn text(&self) -> Option<&str> {
        match self {
            Self::Quoted(text) => Some(text),
            Self::Plain(text) if !NOT_TEXT.is_match(text) => Some(text),
            _ => None,
        }
    }

    /// Both programs' yes and no.
    pub(super) fn truth(&self) -> Option<bool> {
        let (Self::Plain(text) | Self::Quoted(text)) = self else {
            return None;
        };
        if let Self::Plain(text) = self
            && let Ok(number) = text.parse::<f64>()
        {
            return [(1.0, true), (0.0, false)]
                .into_iter()
                .find_map(|(value, truth)| (value == number).then_some(truth));
        }
        match text.trim().to_lowercase().as_str() {
            "true" | "yes" | "on" | "y" => Some(true),
            "false" | "no" | "off" | "n" => Some(false),
            _ => None,
        }
    }
}

pub(super) type Fields = HashMap<String, Field>;

fn quote(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// Quotes plain values that contain `: `.
pub(super) fn quote_colons(head: &str) -> String {
    LINE.replace_all(head, |line: &Captures<'_>| {
        let (key, value) = (&line[1], &line[2]);
        let raw = COMMENT
            .find(value)
            .map_or(value, |comment| &value[..comment.start()]);
        let scalar = raw.trim_end_matches([' ', '\t']);
        if !COLON.is_match(raw) || NOT_PLAIN.is_match(scalar) {
            return line[0].to_owned();
        }
        format!("{key}{}{}", quote(scalar), &value[scalar.len()..])
    })
    .into_owned()
}

/// Quotes values of one line with characters that mean something in YAML.
pub(super) fn quote_special(head: &str) -> String {
    VALUE
        .replace_all(head, |line: &Captures<'_>| {
            let (key, value) = (&line[1], line[2].trim_end());
            if BLOCK.is_match(value) || QUOTED.is_match(value) || NODE.is_match(value) {
                return line[0].to_owned();
            }
            let scalar = COMMENT.find(value).map_or(value, |comment| {
                value[..comment.start()].trim_end_matches([' ', '\t'])
            });
            if !SPECIAL.is_match(scalar) {
                return line[0].to_owned();
            }
            format!("{key}{}{}", quote(scalar), &value[scalar.len()..])
        })
        .into_owned()
}

/// The fields of a head; none when it says nothing. Fails when it is not a YAML map; `or_list`
/// takes a list for a map without fields.
pub(super) fn fields(head: &str, or_list: bool) -> Result<Option<Fields>, ()> {
    let mut events = Parser::new_from_str(head);
    let mut next = move || match events.next() {
        Some(Ok((event, _))) => Ok(event),
        _ => Err(()),
    };
    let mut found = None;
    loop {
        match next()? {
            Event::StreamEnd => return Ok(found),
            Event::StreamStart | Event::DocumentStart(_) | Event::DocumentEnd | Event::Nothing => {}
            _ if found.is_some() => return Err(()),
            Event::Scalar(text, ScalarStyle::Plain, ..) if is_null(&text) => {}
            Event::MappingStart(..) => found = Some(mapping(&mut next)?),
            list @ Event::SequenceStart(..) if or_list => {
                skip(list, &mut next)?;
                found = Some(Fields::new());
            }
            _ => return Err(()),
        }
    }
}

fn mapping<'a>(next: &mut impl FnMut() -> Result<Event<'a>, ()>) -> Result<Fields, ()> {
    let mut fields = Fields::new();
    loop {
        let name = match next()? {
            Event::MappingEnd => return Ok(fields),
            Event::Scalar(name, ..) => name.into_owned(),
            event => {
                skip(event, next)?;
                skip(next()?, next)?;
                continue;
            }
        };
        let field = match next()? {
            Event::Scalar(text, ScalarStyle::Plain, _, None) => Field::Plain(text.into_owned()),
            Event::Scalar(text, ..) => Field::Quoted(text.into_owned()),
            event => {
                skip(event, next)?;
                Field::Nested
            }
        };
        if fields.insert(name, field).is_some() {
            return Err(());
        }
    }
}

fn skip<'a>(event: Event<'a>, next: &mut impl FnMut() -> Result<Event<'a>, ()>) -> Result<(), ()> {
    let mut depth = 0_usize;
    let mut event = event;
    loop {
        match event {
            Event::MappingStart(..) | Event::SequenceStart(..) => depth += 1,
            Event::MappingEnd | Event::SequenceEnd => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            return Ok(());
        }
        event = next()?;
    }
}
