//! A YAML document as a tree that remembers where everything was written.

use saphyr_parser::{Event, Parser, ScalarStyle, Span};

const MAX_BYTES: usize = 512 * 1024;
const MAX_DEPTH: usize = 64;

/// A line and column, both from 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pos {
    pub line: usize,
    pub column: usize,
}

/// Something wrong with a workflow file, at the place it is wrong.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {}, column {}: {message}", pos.line, pos.column)]
pub struct Problem {
    pub pos: Pos,
    pub message: String,
}

impl Problem {
    pub fn new(pos: Pos, message: impl Into<String>) -> Self {
        Self {
            pos,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Seq(Vec<Node>),
    Map(Vec<(Key, Node)>),
}

#[derive(Debug, Clone)]
pub struct Key {
    pub pos: Pos,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Node {
    pub pos: Pos,
    pub value: Value,
}

fn pos(span: Span) -> Pos {
    Pos {
        line: span.start.line(),
        column: span.start.col() + 1,
    }
}

fn plain(text: &str) -> Value {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        _ => {
            if let Ok(int) = text.parse::<i64>() {
                Value::Int(int)
            } else if text.bytes().any(|b| b.is_ascii_digit())
                && text
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b))
                && let Ok(float) = text.parse::<f64>()
            {
                Value::Float(float)
            } else {
                Value::String(text.to_owned())
            }
        }
    }
}

struct Reader<'a> {
    events: Parser<'a, saphyr_parser::StrInput<'a>>,
}

impl<'a> Reader<'a> {
    fn next(&mut self) -> Result<(Event<'a>, Span), Problem> {
        match self.events.next() {
            Some(Ok(event)) => Ok(event),
            Some(Err(error)) => Err(Problem::new(
                Pos {
                    line: error.marker().line(),
                    column: error.marker().col() + 1,
                },
                error.info().to_owned(),
            )),
            None => Err(Problem::new(Pos::default(), "The file ends too early.")),
        }
    }

    fn node(&mut self, event: Event<'a>, span: Span, depth: usize) -> Result<Node, Problem> {
        let at = pos(span);
        if depth > MAX_DEPTH {
            return Err(Problem::new(at, "Nested too deeply."));
        }
        let tagged = || Problem::new(at, "YAML tags are not supported.");
        let value = match event {
            Event::Scalar(text, style, _, tag) => {
                if tag.is_some() {
                    return Err(tagged());
                }
                if style == ScalarStyle::Plain {
                    plain(&text)
                } else {
                    Value::String(text.into_owned())
                }
            }
            Event::SequenceStart(_, tag) => {
                if tag.is_some() {
                    return Err(tagged());
                }
                let mut items = Vec::new();
                loop {
                    let (event, span) = self.next()?;
                    if matches!(event, Event::SequenceEnd) {
                        break;
                    }
                    items.push(self.node(event, span, depth + 1)?);
                }
                Value::Seq(items)
            }
            Event::MappingStart(_, tag) => {
                if tag.is_some() {
                    return Err(tagged());
                }
                let mut entries: Vec<(Key, Node)> = Vec::new();
                loop {
                    let (event, span) = self.next()?;
                    if matches!(event, Event::MappingEnd) {
                        break;
                    }
                    let key_pos = pos(span);
                    let Event::Scalar(name, ..) = event else {
                        return Err(Problem::new(key_pos, "A key must be plain text."));
                    };
                    let name = name.into_owned();
                    if entries.iter().any(|(key, _)| key.name == name) {
                        return Err(Problem::new(key_pos, format!("`{name}` is written twice.")));
                    }
                    let (event, span) = self.next()?;
                    let value = self.node(event, span, depth + 1)?;
                    entries.push((Key { pos: key_pos, name }, value));
                }
                Value::Map(entries)
            }
            Event::Alias(_) => {
                return Err(Problem::new(at, "YAML aliases are not supported."));
            }
            _ => return Err(Problem::new(at, "Unexpected YAML.")),
        };
        Ok(Node { pos: at, value })
    }
}

/// The one document of `source`.
pub fn parse(source: &str) -> Result<Node, Problem> {
    let start = Pos { line: 1, column: 1 };
    if source.len() > MAX_BYTES {
        return Err(Problem::new(start, "The file is larger than 512 KiB."));
    }
    let mut reader = Reader {
        events: Parser::new_from_str(source),
    };
    let mut document = None;
    loop {
        let (event, span) = reader.next()?;
        match event {
            Event::StreamEnd => break,
            Event::StreamStart | Event::DocumentStart(_) | Event::DocumentEnd | Event::Nothing => {}
            event => {
                if document.is_some() {
                    return Err(Problem::new(pos(span), "One workflow per file."));
                }
                document = Some(reader.node(event, span, 0)?);
            }
        }
    }
    document.ok_or_else(|| Problem::new(start, "The file is empty."))
}
