//! The text of what the agent writes.

use serde_json::Value;

const MAX_CHUNK_CHARS: usize = 65_536;

/// The text shown for a content block; anything but text is named, not inlined.
#[must_use]
pub fn display_text(content: &Value) -> Option<String> {
    let field = |value: &Value, max: usize| -> String {
        value
            .as_str()
            .map_or("", str::trim)
            .chars()
            .take(max)
            .collect()
    };
    let uri = |value: &Value| {
        let uri = field(value, 4_096);
        if uri.to_ascii_lowercase().starts_with("data:") {
            String::new()
        } else {
            uri
        }
    };
    let bounded = |text: &str| text.chars().take(MAX_CHUNK_CHARS).collect::<String>();
    let or = |text: String, fallback: &str| {
        if text.is_empty() {
            fallback.to_owned()
        } else {
            text
        }
    };
    let suffix = |uri: String| {
        if uri.is_empty() {
            uri
        } else {
            format!(": {uri}")
        }
    };
    Some(match content["type"].as_str()? {
        "text" => bounded(content["text"].as_str()?),
        "resource_link" => {
            let label = or(
                or(field(&content["title"], 512), &field(&content["name"], 512)),
                "resource",
            );
            let description = field(&content["description"], 2_048);
            let uri = uri(&content["uri"]);
            let head = if description.is_empty() {
                label
            } else {
                format!("{label}: {description}")
            };
            if uri.is_empty() {
                head
            } else {
                format!("{head}\n{uri}")
            }
        }
        "resource" => {
            let resource = &content["resource"];
            match resource["text"].as_str() {
                Some(text) => bounded(text),
                None => {
                    let mime = field(&resource["mimeType"], 256);
                    let mime = if mime.is_empty() {
                        mime
                    } else {
                        format!(" ({mime})")
                    };
                    format!(
                        "[ACP binary resource{mime}{}]",
                        suffix(uri(&resource["uri"]))
                    )
                }
            }
        }
        "image" => format!(
            "[ACP image ({}){}]",
            or(field(&content["mimeType"], 256), "unknown type"),
            suffix(uri(&content["uri"]))
        ),
        "audio" => format!(
            "[ACP audio ({})]",
            or(field(&content["mimeType"], 256), "unknown type")
        ),
        other => format!(
            "[Unsupported ACP content: {}]",
            other.chars().take(128).collect::<String>()
        ),
    })
}

/// Whether text without a message id stops inside a code block or span, where a tool call must
/// not split it.
#[must_use]
pub fn ends_inside_code(text: &str) -> bool {
    let mut fence: Option<(char, usize)> = None;
    let mut ticks = 0;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let indented = line.len() - line.trim_start_matches(' ').len();
        let body = &line[indented..];
        let marker = body.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = marker.map_or(0, |marker| {
            body.chars().take_while(|c| *c == marker).count()
        });
        let rest = &body[run..];
        if let Some((open, length)) = fence {
            if indented <= 3 && marker == Some(open) && run >= length && rest.trim().is_empty() {
                fence = None;
                ticks = 0;
            }
            continue;
        }
        if indented <= 3
            && run >= 3
            && let Some(marker) = marker
            && (marker == '~' || !rest.contains('`'))
        {
            fence = Some((marker, run));
            ticks = 0;
            continue;
        }
        if line.trim().is_empty() {
            ticks = 0;
            continue;
        }
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if ticks == 0 && c == '\\' {
                chars.next();
                continue;
            }
            if c != '`' {
                continue;
            }
            let mut length = 1;
            while chars.next_if_eq(&'`').is_some() {
                length += 1;
            }
            if ticks == 0 {
                ticks = length;
            } else if ticks == length {
                ticks = 0;
            }
        }
    }
    fence.is_some() || ticks > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_call_does_not_split_text_inside_code() {
        assert!(ends_inside_code("see ```rust\n```rust\nfn"));
        assert!(ends_inside_code("an `open span"));
        assert!(!ends_inside_code("```\ncode\n```\nand `closed`"));
    }
}
