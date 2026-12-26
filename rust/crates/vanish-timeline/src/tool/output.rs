//! What a tool's output says: failure signals and the few fields the timeline reads from a result
//! envelope.

use serde_json::{Map, Value};

use crate::re::Matches as _;
use crate::text::{trimmed, utf16_len};

const MAX_PARSED_BYTES: usize = 16_384;
const MAX_THREAD_READ_BYTES: usize = 128 * 1024;
const MAX_CONTENT_BLOCKS: usize = 32;
const MAX_ENVELOPE_DEPTH: usize = 4;
const MAX_ENVELOPE_NODES: usize = 128;
const SEND_TO_USER_MAX_LENGTH: usize = 4_000;
const TERMINAL_OUTPUT_MARKER: &str = "\nCommand output:\n";

/// A tool result unwrapped from MCP content blocks and JSON strings.
#[derive(Debug, Default)]
pub(crate) struct Envelope {
    pub data: Option<Map<String, Value>>,
    pub failed: bool,
}

struct Budget {
    bytes: usize,
    nodes: usize,
    exceeded: bool,
}

impl Budget {
    fn spend_node(&mut self, depth: usize) -> bool {
        if depth > MAX_ENVELOPE_DEPTH || self.nodes == 0 {
            self.exceeded = true;
            return false;
        }
        self.nodes -= 1;
        true
    }
}

fn read_string(text: &str, budget: &mut Budget, depth: usize) -> Envelope {
    if text.len() > budget.bytes {
        budget.exceeded = true;
        return Envelope::default();
    }
    budget.bytes -= text.len();
    let start = text.trim_start_matches(['\t', '\n', '\r', ' ']);
    if !start.starts_with(['{', '[', '"']) {
        return Envelope::default();
    }
    match serde_json::from_str::<Value>(text) {
        Ok(value) => read(&value, budget, depth + 1),
        Err(_) => Envelope::default(),
    }
}

fn read(value: &Value, budget: &mut Budget, depth: usize) -> Envelope {
    if !budget.spend_node(depth) {
        return Envelope::default();
    }
    match value {
        Value::String(text) => read_string(text, budget, depth),
        Value::Array(blocks) => {
            if blocks.len() > MAX_CONTENT_BLOCKS {
                budget.exceeded = true;
                return Envelope::default();
            }
            let mut out = Envelope::default();
            for block in blocks {
                let text = block.get("text");
                let inner = text
                    .and_then(|text| text.get("text"))
                    .filter(|inner| !inner.is_null())
                    .or(text);
                let result = match inner {
                    Some(inner) => read(inner, budget, depth + 1),
                    None => {
                        budget.spend_node(depth + 1);
                        Envelope::default()
                    }
                };
                if out.data.is_none() {
                    out.data = result.data;
                }
                out.failed |= result.failed;
                if budget.exceeded {
                    break;
                }
            }
            out
        }
        Value::Object(record) => {
            let flag = |key: &str| record.get(key) == Some(&Value::Bool(true));
            let failed = flag("isError")
                || flag("is_error")
                || record.get("_tag").and_then(Value::as_str) == Some("OrchestratorMcpFailure")
                || record.get("error").is_some_and(|error| !error.is_null());
            let present = |key: &str| record.get(key).filter(|value| !value.is_null());
            let nested = match present("structuredContent").or_else(|| present("content")) {
                Some(content) => Some(read(content, budget, depth + 1)),
                None => record
                    .get("output")
                    .and_then(Value::as_str)
                    .and_then(|text| {
                        let at = text.find(TERMINAL_OUTPUT_MARKER)?;
                        budget.spend_node(depth + 1).then(|| {
                            read_string(
                                &text[at + TERMINAL_OUTPUT_MARKER.len()..],
                                budget,
                                depth + 1,
                            )
                        })
                    }),
            };
            match nested {
                Some(nested) => Envelope {
                    failed: failed || nested.failed,
                    data: nested.data,
                },
                None => Envelope {
                    data: Some(record.clone()),
                    failed,
                },
            }
        }
        _ => Envelope::default(),
    }
}

/// Unwraps a tool result; a result too large to read keeps only its failure.
pub(crate) fn envelope(output: &Value, thread_read: bool) -> Envelope {
    let mut budget = Budget {
        bytes: if thread_read {
            MAX_THREAD_READ_BYTES
        } else {
            MAX_PARSED_BYTES
        },
        nodes: MAX_ENVELOPE_NODES,
        exceeded: false,
    };
    let mut out = read(output, &mut budget, 0);
    if budget.exceeded {
        out.data = None;
    }
    out
}

/// `send_to_user`'s text.
pub(crate) fn sent_message(output: &Value) -> Option<String> {
    let result = envelope(output, false);
    if result.failed {
        return None;
    }
    let text = result.data?.remove("sentMessage")?;
    let text = text.as_str()?;
    (trimmed(text).is_some() && utf16_len(text) <= SEND_TO_USER_MAX_LENGTH).then(|| text.to_owned())
}

re!(
    FAILURE_HINT,
    r"(?i)enoent|no such|no files found|not found|commandnotfound|not recognized|cannot (?:find path|be found)|exit"
);
re!(
    FAILURE_PHRASE,
    r"(?i)file not found|no files found|enoent|no such file|commandnotfoundexception|command not found|is not recognized as the name of a cmdlet|a parameter cannot be found that matches parameter name"
);
re!(EXIT_PHRASE, r"(?i)exit(?:ed)? with exit code\s+[1-9][0-9]*");
re!(
    EXIT_LINE,
    r"(?im)^[ \t]*(?:(?:command|process)[ \t]+)?exit(?:ed)? with code[ \t]+[1-9][0-9]*\.?[ \t]*\r?$"
);
re!(EXIT_CODE, r"(?i)exit code\s*[:\s]\s*[1-9][0-9]*(?-u:\b)");

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let n = needle.as_bytes();
    haystack
        .as_bytes()
        .windows(n.len())
        .any(|window| window.eq_ignore_ascii_case(n))
}

/// Some providers report completion even when the output describes a failure.
pub(crate) fn output_indicates_failure(text: &str) -> bool {
    if !FAILURE_HINT.hits(text) {
        return false;
    }
    if FAILURE_PHRASE.hits(text) || EXIT_PHRASE.hits(text) {
        return true;
    }
    (contains_ascii_ci(text, "cannot find path")
        && contains_ascii_ci(text, "because it does not exist"))
        || (contains_ascii_ci(text, "is not recognized") && contains_ascii_ci(text, "the term '"))
        || EXIT_LINE.hits(text)
        || EXIT_CODE.hits(text)
}
