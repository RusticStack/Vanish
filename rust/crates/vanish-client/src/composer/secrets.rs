//! Keys and passwords the user pastes or types: they go to the server and nowhere else.

use std::collections::HashSet;
use std::fmt;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

/// A longer line is no key.
const MAX_LINE: usize = 512;
const MAX_NAME: usize = 64;
/// What the server takes for one secret.
pub const MAX_SECRET: usize = 4_096;

#[derive(Clone, Copy, PartialEq)]
enum Body {
    /// Letters and digits without a pattern, which a readable name does not have.
    Mixed,
    Letters,
    /// The shape alone is telling enough.
    Any,
}

// Known shapes only: a wrong guess gets in the way of an ordinary paste. Group 1 is the prefix,
// group 2 the random part where it does not reach to the end.
const SHAPES: &[(&str, &str, Body)] = &[
    (
        "OPENROUTER_API_KEY",
        r"^(sk-or-v1-)[0-9a-f]{64}$",
        Body::Any,
    ),
    (
        "ANTHROPIC_API_KEY",
        r"^(sk-ant-(?:api03|admin01)-)([A-Za-z0-9_-]{93})AA$",
        Body::Mixed,
    ),
    (
        "CLAUDE_CODE_OAUTH_TOKEN",
        r"^(sk-ant-oat01-)[A-Za-z0-9_-]{80,120}$",
        Body::Mixed,
    ),
    (
        "OPENAI_API_KEY",
        r"^(sk-(?:proj|svcacct|admin)-)(?:[A-Za-z0-9_-]{74}|[A-Za-z0-9_-]{58})T3BlbkFJ(?:[A-Za-z0-9_-]{74}|[A-Za-z0-9_-]{58})$",
        Body::Mixed,
    ),
    (
        "OPENAI_API_KEY",
        r"^(sk-)[A-Za-z0-9]{20}T3BlbkFJ[A-Za-z0-9]{20}$",
        Body::Mixed,
    ),
    (
        "GITHUB_TOKEN",
        r"^(gh[pousr]_)[A-Za-z0-9]{36}$",
        Body::Mixed,
    ),
    (
        "GITHUB_TOKEN",
        r"^(github_pat_)[A-Za-z0-9]{22}_[A-Za-z0-9]{59}$",
        Body::Mixed,
    ),
    ("GOOGLE_API_KEY", r"^(AIza)[0-9A-Za-z_-]{35}$", Body::Mixed),
    ("GROQ_API_KEY", r"^(gsk_)[A-Za-z0-9]{52}$", Body::Mixed),
    ("XAI_API_KEY", r"^(xai-)[A-Za-z0-9]{80}$", Body::Mixed),
    ("HF_TOKEN", r"^(hf_)[A-Za-z]{34}$", Body::Letters),
    (
        "PERPLEXITY_API_KEY",
        r"^(pplx-)[A-Za-z0-9]{48}$",
        Body::Mixed,
    ),
    (
        "REPLICATE_API_TOKEN",
        r"^(r8_)[A-Za-z0-9]{37}$",
        Body::Mixed,
    ),
    (
        "STRIPE_SECRET_KEY",
        r"^((?:sk|rk)_(?:live|test)_)[A-Za-z0-9]{24,247}$",
        Body::Mixed,
    ),
    ("NPM_TOKEN", r"^(npm_)[A-Za-z0-9]{36}$", Body::Mixed),
    (
        "LINEAR_API_KEY",
        r"^(lin_api_)[A-Za-z0-9]{40}$",
        Body::Mixed,
    ),
    (
        "SENDGRID_API_KEY",
        r"^(SG\.)[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}$",
        Body::Mixed,
    ),
    (
        "SLACK_TOKEN",
        r"^(xox[bp]-)[0-9]{6,}-[0-9]{6,}(?:-[0-9]{6,})?-[A-Za-z0-9]{24,64}$",
        Body::Any,
    ),
];

// Build tools send variables with these prefixes to every browser: nothing in them is secret.
const PUBLIC_PREFIXES: &[&str] = &[
    "NEXT_PUBLIC_",
    "NUXT_PUBLIC_",
    "EXPO_PUBLIC_",
    "PUBLIC_",
    "VITE_",
    "REACT_APP_",
    "VUE_APP_",
    "GATSBY_",
    "STORYBOOK_",
];

struct Patterns {
    shapes: Vec<(&'static str, Regex, Body)>,
    assignment: Regex,
}

static PATTERNS: LazyLock<Option<Patterns>> = LazyLock::new(|| {
    let shapes = SHAPES
        .iter()
        .map(|(name, pattern, body)| Some((*name, Regex::new(pattern).ok()?, *body)))
        .collect::<Option<_>>()?;
    let quoted = [r#""([^\s"'#]+)""#, r"'([^\s\x22'#]+)'", r#"([^\s"'#]+)"#].join("|");
    let assignment = format!(
        r"^(?:export[ \t]+)?([A-Za-z_][A-Za-z0-9_]{{0,63}})[ \t]*=[ \t]*(?:{quoted})(?:[ \t]*#.*)?$"
    );
    Some(Patterns {
        shapes,
        assignment: Regex::new(&assignment).ok()?,
    })
});

/// A key found in a pasted text.
#[derive(Clone, PartialEq, Eq)]
pub struct PastedKey {
    /// The name written before it, or the usual one of its kind.
    pub name: String,
    pub value: String,
    /// The bytes of its line.
    pub line: Range<usize>,
}

impl fmt::Debug for PastedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PastedKey")
            .field("name", &self.name)
            .field("line", &self.line)
            .finish_non_exhaustive()
    }
}

fn looks_random(body: &str, kind: Body) -> bool {
    let two_capitals = body
        .as_bytes()
        .windows(2)
        .any(|pair| pair.iter().all(u8::is_ascii_uppercase));
    kind == Body::Any
        || (two_capitals
            && body.bytes().any(|byte| byte.is_ascii_lowercase())
            && (kind == Body::Letters || body.bytes().any(|byte| byte.is_ascii_digit())))
}

fn kind_of(patterns: &Patterns, value: &str) -> Option<&'static str> {
    let (name, found, body) = patterns
        .shapes
        .iter()
        .find_map(|(name, shape, body)| Some((*name, shape.captures(value)?, *body)))?;
    let prefix = found.get(1).map_or(0, |prefix| prefix.end());
    let random = found
        .get(2)
        .map_or(&value[prefix..], |random| random.as_str());
    looks_random(random, body).then_some(name)
}

fn key_in_line(patterns: &Patterns, line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.len() > MAX_LINE {
        return None;
    }
    let Some(assigned) = patterns.assignment.captures(line) else {
        return Some((kind_of(patterns, line)?.to_owned(), line.to_owned()));
    };
    let name = &assigned[1];
    let upper = name.to_ascii_uppercase();
    if PUBLIC_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
    {
        return None;
    }
    let value = assigned
        .get(2)
        .or_else(|| assigned.get(3))
        .or_else(|| assigned.get(4))?
        .as_str();
    kind_of(patterns, value)?;
    Some((name.to_owned(), value.to_owned()))
}

/// The keys in a pasted text, each a line of its own. Known shapes only.
#[must_use]
pub fn pasted_keys(text: &str) -> Vec<PastedKey> {
    let Some(patterns) = PATTERNS.as_ref() else {
        return Vec::new();
    };
    let mut names: HashSet<String> = HashSet::new();
    let mut keys = Vec::new();
    let mut start = 0;
    for piece in text.split_inclusive(['\n', '\r']) {
        let line = piece.trim_end_matches(['\n', '\r']);
        if let Some((name, value)) = key_in_line(patterns, line) {
            let name = unique_name(&name, &names);
            names.insert(name.clone());
            keys.push(PastedKey {
                name,
                value,
                line: start..start + line.len(),
            });
        }
        start += piece.len();
    }
    keys
}

/// `name`, or `name_2`, `name_3` when it is taken.
fn unique_name(name: &str, taken: &HashSet<String>) -> String {
    let mut candidate = name.to_owned();
    let mut index = 2;
    while taken.contains(&candidate) {
        let suffix = format!("_{index}");
        candidate = name
            .chars()
            .take(MAX_NAME - suffix.len())
            .collect::<String>()
            + &suffix;
        index += 1;
    }
    candidate
}

/// What the message carries in place of a stored secret: the agent needs only its file.
#[must_use]
pub fn secret_reference(name: &str, file: &str) -> String {
    format!("{name} (saved in `{file}`; read it inside commands and never print it)")
}

/// The pasted text with each key replaced by where it is kept. `files` are in the order of
/// `keys`.
#[must_use]
pub fn without_keys(text: &str, keys: &[PastedKey], files: &[String]) -> String {
    let mut safe = String::with_capacity(text.len());
    let mut end = 0;
    for (key, file) in keys.iter().zip(files) {
        safe.push_str(&text[end..key.line.start]);
        safe.push_str(&secret_reference(&key.name, file));
        end = key.line.end;
    }
    safe.push_str(&text[end..]);
    safe
}

/// Checks a secret that the user typed under a name of their own.
///
/// # Errors
/// What is wrong with it, in words for the user. The value is in none of them.
pub fn check_secret(name: &str, value: &str) -> Result<(), &'static str> {
    let word = name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if name.is_empty() || !word || name.as_bytes()[0].is_ascii_digit() {
        return Err("Use letters, digits and underscores, starting with a letter or underscore.");
    }
    if name.len() > MAX_NAME {
        return Err("The name can have up to 64 characters.");
    }
    if PATTERNS
        .as_ref()
        .is_some_and(|patterns| key_in_line(patterns, name).is_some())
    {
        return Err("The name looks like the key itself. Type a name for it.");
    }
    if value.trim().is_empty() {
        return Err("Type the value to keep.");
    }
    if value.trim().encode_utf16().count() > MAX_SECRET {
        return Err("The value can have up to 4,096 characters.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No real key: the shape of one, put together here.
    fn key() -> String {
        format!("ghp_{}", "aB3dEFgh1".repeat(4))
    }

    #[test]
    fn a_pasted_key_is_found_with_its_name_and_leaves_the_text() {
        let text = format!(
            "Use these:\nexport DEPLOY_TOKEN=\"{}\" # mine\r\n{}\n",
            key(),
            key()
        );
        let keys = pasted_keys(&text);
        let names: Vec<&str> = keys.iter().map(|key| key.name.as_str()).collect();
        assert_eq!(names, ["DEPLOY_TOKEN", "GITHUB_TOKEN"]);
        assert!(keys.iter().all(|found| found.value == key()));

        let safe = without_keys(&text, &keys, &["/s/1".to_owned(), "/s/2".to_owned()]);
        assert!(!safe.contains("ghp_"));
        assert!(safe.starts_with("Use these:\nDEPLOY_TOKEN (saved in `/s/1`; read it"));
        assert!(!format!("{keys:?}").contains("ghp_"));
    }

    #[test]
    fn what_only_resembles_a_key_is_pasted_as_it_is() {
        let readable = format!("ghp_{}", "getUserName1".repeat(3));
        for text in [
            "",
            "hello",
            &readable,
            &format!("VITE_TOKEN={}", key()),
            &format!("see {} there", key()),
        ] {
            assert_eq!(pasted_keys(text), [], "{text}");
        }
    }

    #[test]
    fn equal_names_are_told_apart() {
        let text = format!("{}\n{}", key(), key());
        let names: Vec<String> = pasted_keys(&text).into_iter().map(|key| key.name).collect();
        assert_eq!(names, ["GITHUB_TOKEN", "GITHUB_TOKEN_2"]);
    }

    #[test]
    fn a_typed_secret_needs_a_usable_name_and_a_value() {
        assert!(check_secret("DB_PASSWORD", "x").is_ok());
        for (name, value) in [
            ("", "x"),
            ("1A", "x"),
            ("A-B", "x"),
            ("A", " "),
            (&key(), "x"),
        ] {
            assert!(check_secret(name, value).is_err(), "{name}");
        }
    }
}
