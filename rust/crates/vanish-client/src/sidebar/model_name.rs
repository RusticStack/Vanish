//! The short names of models (`modelShortName.ts`, `providerIconUtils.ts`): the agent's icon beside
//! them already says which family they are of.

use crate::contracts::ServerProviderModel;

const FAMILIES: [&str; 6] = ["Claude ", "GPT-", "GPT ", "Gemini ", "Muse ", "Grok "];

/// Words for a variant within a family. Alone they name no model: away from the family's own
/// agent no icon says what "4 Pro" is.
const VARIANTS: [&str; 29] = [
    "pro",
    "flash",
    "mini",
    "max",
    "lite",
    "nano",
    "ultra",
    "plus",
    "fast",
    "turbo",
    "preview",
    "latest",
    "thinking",
    "reasoning",
    "build",
    "code",
    "image",
    "vision",
    "audio",
    "live",
    "custom",
    "tools",
    "exp",
    "experimental",
    "chat",
    "tts",
    "stt",
    "non",
    "transcribe",
];

/// The name beside the icon of the agent `driver`.
pub(crate) fn model_name(model: &ServerProviderModel, driver: &str) -> String {
    let name = match model.short_name.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => name.to_owned(),
        None => short_name(&model.name, driver).unwrap_or_else(|| model.name.clone()),
    };
    match model.sub_provider.as_deref() {
        Some(maker) => without_maker(&name, maker.trim()).to_owned(),
        None => name,
    }
}

/// `Anthropic: Claude Opus` and `anthropic/claude` without the maker, unless nothing is left.
fn without_maker<'n>(name: &'n str, maker: &str) -> &'n str {
    let is_maker = |start: &&str| !maker.is_empty() && start.to_lowercase() == maker.to_lowercase();
    let Some(start) = name.get(..maker.len()).filter(is_maker) else {
        return name;
    };
    let rest = &name[start.len()..];
    let words = rest.trim_start();
    let after_mark = words
        .strip_prefix(['.', ':', '/', '-'])
        .map(str::trim_start)
        .or((words.len() < rest.len()).then_some(words));
    after_mark
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
        .unwrap_or(name)
}

fn short_name(name: &str, driver: &str) -> Option<String> {
    let bare = without_vendor(name);
    let short = without_family(bare, driver).or_else(|| names_model(bare).then(|| bare.to_owned()));
    short.filter(|short| short != name)
}

/// `OpenAI: GPT-5` without the part before the colon.
fn without_vendor(name: &str) -> &str {
    const LONGEST: usize = 25;
    let Some((vendor, rest)) = name.split_once(": ") else {
        return name;
    };
    let is_vendor = vendor.starts_with(|first: char| first.is_ascii_uppercase())
        && vendor.len() <= LONGEST
        && vendor
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.&- ".contains(&byte));
    if is_vendor && rest.starts_with(|first: char| !first.is_whitespace()) {
        rest
    } else {
        name
    }
}

fn without_family(name: &str, driver: &str) -> Option<String> {
    let (family, rest) = FAMILIES
        .iter()
        .find_map(|family| Some((*family, name.strip_prefix(family)?.trim())))?;
    let is_own = match driver {
        "codex" => family.starts_with("GPT"),
        "claudeAgent" => family == "Claude ",
        "antigravity" => family == "Gemini ",
        _ => false,
    };
    let is_name = if is_own {
        words(rest).next().is_some()
    } else {
        names_model(rest)
    };
    is_name.then(|| {
        if rest.contains(char::is_whitespace) {
            rest.to_owned()
        } else {
            rest.replace('-', " ")
        }
    })
}

/// The words that are no version number, without what stands in brackets.
fn words(text: &str) -> impl Iterator<Item = String> {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, bracket)) = rest.split_once('(') {
        plain.push_str(before);
        match bracket.split_once(')') {
            Some((_, after)) => {
                plain.push(' ');
                rest = after;
            }
            None => {
                plain.push('(');
                rest = bracket;
            }
        }
    }
    plain.push_str(rest);
    plain
        .split(|mark: char| mark.is_whitespace() || mark == '-')
        .filter(|word| !word.is_empty() && !is_version(word))
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .into_iter()
}

fn is_version(word: &str) -> bool {
    let word = word.strip_prefix(['v', 'V']).unwrap_or(word);
    let number = word
        .strip_suffix(|last: char| last.is_ascii_alphabetic())
        .unwrap_or(word);
    number
        .split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|digit| digit.is_ascii_digit()))
}

fn names_model(text: &str) -> bool {
    words(text).any(|word| !VARIANTS.contains(&word.as_str()))
}

/// A readable name for a model its account does not list, `claude-opus-4-5` as `Claude Opus 4.5`.
pub(crate) fn model_name_from_slug(slug: &str) -> String {
    let start = slug.rfind('/').map_or(0, |at| at + 1);
    let (maker, name) = slug.split_at(start);
    let lower = name.to_ascii_lowercase();
    let has_version = |family: &str| {
        lower
            .strip_prefix(family)
            .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_digit()))
    };
    if has_version("gpt-") {
        let mut shown = format!("{maker}GPT");
        let mut starts_word = false;
        for letter in name[3..].chars() {
            shown.push(if starts_word && letter.is_ascii_lowercase() {
                letter.to_ascii_uppercase()
            } else {
                letter
            });
            starts_word = letter == '-';
        }
        return shown;
    }
    let claude = [
        "claude-opus-",
        "claude-sonnet-",
        "claude-haiku-",
        "claude-fable-",
    ]
    .into_iter()
    .find(|family| has_version(family));
    if claude.is_none()
        && !["gemini-", "grok-", "composer-"]
            .iter()
            .any(|own| has_version(own))
    {
        return slug.to_owned();
    }
    let name = claude.map_or_else(|| name.to_owned(), |family| with_dot(name, family.len()));
    let words: Vec<String> = name
        .split('-')
        .map(|word| {
            let mut letters = word.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect())
                .unwrap_or_default()
        })
        .collect();
    format!("{maker}{}", words.join(" "))
}

/// Joins the two parts of a version that starts at `at`: `4-5` is 4.5, a date is not.
fn with_dot(name: &str, at: usize) -> String {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let major = at + digits(&name[at..]);
    let Some(rest) = name[major..].strip_prefix('-') else {
        return name.to_owned();
    };
    let minor = digits(rest);
    let ends = matches!(rest.as_bytes().get(minor), None | Some(b'-' | b'['));
    if (1..=2).contains(&minor) && ends {
        format!("{}.{rest}", &name[..major])
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_leave_out_what_the_icon_says() {
        assert_eq!(
            short_name("Claude Opus 4.5", "claudeAgent").as_deref(),
            Some("Opus 4.5")
        );
        assert_eq!(short_name("GPT-5.4", "codex"), None);
        assert_eq!(
            short_name("GPT-5.4-Codex", "codex").as_deref(),
            Some("5.4 Codex")
        );
        assert_eq!(
            short_name("Gemini 3 Pro", "antigravity").as_deref(),
            Some("3 Pro")
        );
        assert_eq!(short_name("Gemini 3 Pro", "codex"), None);
        assert_eq!(
            short_name("OpenAI: GPT-5 Pro", "claudeAgent").as_deref(),
            Some("GPT-5 Pro")
        );
        assert_eq!(without_maker("Anthropic: Opus", "anthropic"), "Opus");
        assert_eq!(without_maker("Anthropic", "anthropic"), "Anthropic");
    }

    #[test]
    fn slugs_read_as_names() {
        for (slug, name) in [
            ("claude-opus-4-5", "Claude Opus 4.5"),
            ("claude-opus-4-5-20251101", "Claude Opus 4.5 20251101"),
            ("claude-sonnet-4-20250514", "Claude Sonnet 4 20250514"),
            ("gpt-5.4-codex", "GPT-5.4-Codex"),
            ("google/gemini-3-pro", "google/Gemini 3 Pro"),
            ("o3", "o3"),
        ] {
            assert_eq!(model_name_from_slug(slug), name);
        }
    }
}
