//! Files and folders as links in a message.

/// The address of what a message carries beside its text.
const CONTEXT: &str = "vanish-context://v1/";
/// UTF-16 units of a label.
const MAX_LABEL: usize = 200;

fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn is_rooted(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with(['/', '\\'])
        || (bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
}

/// A relative path that a reader could take for an address, or for a plain word.
fn needs_dot(path: &str) -> bool {
    let scheme = path.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    !is_rooted(path) && (scheme || !path.contains(['/', '\\', '.']))
}

/// A file or folder as a Markdown link: `[name](encoded/path)`.
#[must_use]
pub fn file_link(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let mut link = String::with_capacity(path.len() * 2 + 4);
    link.push('[');
    for character in base_name(if trimmed.is_empty() { path } else { trimmed }).chars() {
        match character {
            // Entities, because an escaped bracket starts a formula.
            '[' => link.push_str("&#91;"),
            ']' => link.push_str("&#93;"),
            '\\' | '*' | '_' | '~' | '&' | '`' | '<' => {
                link.push('\\');
                link.push(character);
            }
            other => link.push(other),
        }
    }
    link.push_str("](");
    if needs_dot(path) {
        link.push_str("./");
    }
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*';/:@=+$,".contains(&byte) {
            link.push(char::from(byte));
        } else {
            link.push_str(&format!("%{byte:02X}"));
        }
    }
    link.push(')');
    link
}

/// A name that a link to a part of the message can carry.
pub(crate) fn context_label(label: &str, kind: &str) -> String {
    let words: Vec<&str> = label
        .split(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '\\'))
        .filter(|word| !word.is_empty())
        .collect();
    let label = words.join(" ");
    let mut units = 0;
    let cut: String = label
        .chars()
        .take_while(|character| {
            units += character.len_utf16();
            units <= MAX_LABEL
        })
        .collect();
    let cut = cut.trim_end();
    if cut.is_empty() { kind } else { cut }.to_owned()
}

/// A link to a part of the message that is no text: `[label](…/kind/id)`.
pub(crate) fn context_link(kind: &str, id: &str, label: &str) -> String {
    format!("[{}]({CONTEXT}{kind}/{id})", context_label(label, kind))
}

/// The ids of one kind that a text links to.
pub(crate) fn linked<'a>(text: &'a str, kind: &str) -> impl Iterator<Item = &'a str> {
    let start = format!("]({CONTEXT}{kind}/");
    let mut rest = text;
    std::iter::from_fn(move || {
        let at = rest.find(&start)? + start.len();
        let (id, after) = rest[at..].split_once(')')?;
        rest = after;
        Some(id)
    })
}

/// The text with every such link replaced by its label, except the links of the kind `keep`.
pub(crate) fn without_context_links(text: &str, keep: Option<&str>) -> String {
    let start = format!("]({CONTEXT}");
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(&start) {
        let target = &rest[at + start.len()..];
        let kept = keep.is_some_and(|kind| target.starts_with(kind));
        let end = target.find(')').filter(|_| !kept);
        let (before, open) = (&rest[..at], rest[..at].rfind('['));
        match (open, end) {
            (Some(open), Some(end)) => {
                plain.push_str(&before[..open]);
                plain.push_str(&before[open + 1..]);
                rest = &rest[at + start.len() + end + 1..];
            }
            _ => {
                plain.push_str(&rest[..at + start.len()]);
                rest = &rest[at + start.len()..];
            }
        }
    }
    plain.push_str(rest);
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_the_file_and_survives_its_characters() {
        assert_eq!(file_link("src/app.ts"), "[app.ts](src/app.ts)");
        assert_eq!(
            file_link("C:\\My Files\\a_b (1).txt"),
            "[a\\_b (1).txt](C:%5CMy%20Files%5Ca_b%20%281%29.txt)"
        );
        assert_eq!(file_link("Makefile"), "[Makefile](./Makefile)");
        assert_eq!(file_link("docs/"), "[docs](docs/)");
        assert_eq!(
            file_link("src/[id].tsx"),
            "[&#91;id&#93;.tsx](src/%5Bid%5D.tsx)"
        );
    }

    #[test]
    fn context_links_are_found_and_read_as_their_label() {
        let link = context_link("thread", "thread_1", "Fix [the] build\n");
        assert_eq!(link, "[Fix the build](vanish-context://v1/thread/thread_1)");
        let text = format!("See {link} and [x](y).");
        assert_eq!(linked(&text, "thread").collect::<Vec<_>>(), ["thread_1"]);
        assert_eq!(
            without_context_links(&text, None),
            "See Fix the build and [x](y)."
        );
        assert_eq!(without_context_links(&text, Some("thread")), text);
    }
}
