//! Which address a text means (`packages/shared/src/preview.ts`).

use std::sync::LazyLock;

use regex::Regex;
use url::Url;
use vanish_contracts::{
    BrowserSearchEngine, PreviewInvalidUrlError, PreviewInvalidUrlErrorReason, lit,
};

/// Why a text is no page the preview opens.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "Invalid preview URL ({}{}; input length {input_length}). Use an http(s) URL or a schemeless host such as localhost:5173. With preview_open, omit url when creating a new tab to open a blank tab.",
    .reason.text(),
    .protocol.as_ref().map(|protocol| format!(": {protocol}")).unwrap_or_default()
)]
pub struct AddressError {
    /// In UTF-16 units; the text itself may hold a secret and is not repeated.
    pub input_length: usize,
    pub reason: Reason,
    pub protocol: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Empty,
    Parse,
    UnsupportedProtocol,
}

impl Reason {
    fn text(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Parse => "parse",
            Self::UnsupportedProtocol => "unsupported-protocol",
        }
    }
}

impl From<AddressError> for PreviewInvalidUrlError {
    fn from(error: AddressError) -> Self {
        Self {
            tag: lit::PreviewInvalidUrlError,
            #[allow(clippy::cast_precision_loss)]
            input_length: error.input_length as f64,
            reason: match error.reason {
                Reason::Empty => PreviewInvalidUrlErrorReason::Empty,
                Reason::Parse => PreviewInvalidUrlErrorReason::Parse,
                Reason::UnsupportedProtocol => PreviewInvalidUrlErrorReason::UnsupportedProtocol,
            },
            cause: serde_json::json!({ "message": error.to_string() }),
            protocol: error.protocol,
        }
    }
}

/// Never opened, however the text came here.
const NON_WEB_SCHEMES: [&str; 14] = [
    "about:",
    "blob:",
    "chrome:",
    "data:",
    "file:",
    "ftp:",
    "javascript:",
    "mailto:",
    "sms:",
    "ssh:",
    "tel:",
    "view-source:",
    "ws:",
    "wss:",
];

fn pattern(text: &str) -> Regex {
    // Every pattern below is compiled by a test.
    Regex::new(text).unwrap_or_else(|error| unreachable!("{error}"))
}

macro_rules! patterns {
    ($($name:ident = $text:expr;)*) => {
        $(static $name: LazyLock<Regex> = LazyLock::new(|| pattern(&$text));)*

        #[cfg(test)]
        fn compile_all() {
            $(LazyLock::force(&$name);)*
        }
    };
}

const LOCALHOST: &str = r"(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)*localhost\.?";

patterns! {
    SCHEME = r"^([A-Za-z][A-Za-z0-9+.-]*):";
    LOOPBACK_PREFIX = r"(?i)^(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\])(?::|/|$)";
    LOCALHOST_NAME = format!("(?i)^{LOCALHOST}$");
    ADDRESS_HOST = format!(r"(?i)^(?:{LOCALHOST}|[0-9]{{1,3}}(?:\.[0-9]{{1,3}}){{3}}|\[[0-9a-f:.]+\])$");
    // user@domain and nothing else. The last label starts with a letter, so an IPv4 form such as
    // alice@127.1 stays an address.
    BARE_EMAIL = r"^[^\s@:/?#\\]+@(?:[^\s@:/?#\\.]+\.)+\p{L}[^\s@:/?#\\.]*\.?$";
    BARE_HOST_PORT = r"^[^/?#:@]+:[0-9]+(?:[/?#]|$)";
    WITH_AUTHORITY = r"(?i)^(?:[a-z][a-z0-9+.-]*://|https?:/)";
    PROTOCOL_RELATIVE = r"^//[^/?#\\\s]";
    HOST_BEFORE_PATH = r"^([^/?#:@]+|\[[^/?#@]+\])(:[0-9]+)?[/?#]";
    USER = r"^[^@]*@";
    PORT = r":[0-9]+$";
    DOTTED = r"^[^.]+(?:\.[^.]+)+\.?$";
}

fn is_space(character: char) -> bool {
    character == '\u{feff}' || (character.is_whitespace() && character != '\u{85}')
}

fn scheme(text: &str) -> Option<String> {
    let name = SCHEME.captures(text)?.get(1)?.as_str();
    Some(format!("{}:", name.to_ascii_lowercase()))
}

fn error(text: &str, reason: Reason, protocol: Option<String>) -> AddressError {
    AddressError {
        input_length: text.encode_utf16().count(),
        reason,
        protocol,
    }
}

/// The page a text names: http or https, a host of this computer without a scheme over http.
///
/// # Errors
/// When the text is empty, no address, or an address of another kind.
pub fn normalize(raw: &str) -> Result<String, AddressError> {
    let trimmed = raw.trim_matches(is_space);
    if trimmed.is_empty() {
        return Err(error(raw, Reason::Empty, None));
    }
    let named = scheme(trimmed);
    if let Some(named) = &named
        && NON_WEB_SCHEMES.contains(&named.as_str())
    {
        return Err(error(raw, Reason::UnsupportedProtocol, Some(named.clone())));
    }
    let plain = LOOPBACK_PREFIX.is_match(trimmed);
    let explicit = WITH_AUTHORITY.is_match(trimmed)
        || (matches!(named.as_deref(), Some("http:" | "https:"))
            && !BARE_HOST_PORT.is_match(trimmed));
    let candidate = if explicit {
        trimmed.to_owned()
    } else {
        format!("{}://{trimmed}", if plain { "http" } else { "https" })
    };
    let parsed =
        Url::parse(&candidate).map_err(|_| error(raw, Reason::Parse, scheme(&candidate)))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        let protocol = format!("{}:", parsed.scheme());
        return Err(error(raw, Reason::UnsupportedProtocol, Some(protocol)));
    }
    if !explicit && !plain && parsed.host_str().is_some_and(is_this_computer) {
        // Read again instead of changing the scheme: an explicit :443 stays the port.
        return Url::parse(&format!("http://{trimmed}"))
            .map(String::from)
            .map_err(|_| error(raw, Reason::Parse, Some("http:".to_owned())));
    }
    Ok(parsed.into())
}

/// RFC 6761 keeps every *.localhost name on this computer, and Chromium resolves them so.
#[must_use]
pub fn is_this_computer(host: &str) -> bool {
    let host = host.to_lowercase();
    let host = host.strip_prefix('[').unwrap_or(&host);
    let host = host.strip_suffix(']').unwrap_or(host);
    let host = host.trim_end_matches('.');
    matches!(host, "localhost" | "::1" | "::" | "0.0.0.0")
        || host.ends_with(".localhost")
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|address| address.is_loopback())
}

/// Whether an address leads to the computer it is opened on.
#[must_use]
pub fn stays_on_computer(text: &str) -> bool {
    normalize(text)
        .ok()
        .and_then(|address| Url::parse(&address).ok())
        .is_some_and(|url| url.host_str().is_some_and(is_this_computer))
}

/// The page or the search that a text in the address bar means.
///
/// # Errors
/// When the text is empty or names something other than a page, such as a file.
pub fn resolve(raw: &str, search: &str) -> Result<String, AddressError> {
    let trimmed = raw.trim_matches(is_space);
    if WITH_AUTHORITY.is_match(trimmed) || trimmed.is_empty() {
        return normalize(trimmed);
    }
    let relative = PROTOCOL_RELATIVE.is_match(trimmed);
    let address = if relative { &trimmed[2..] } else { trimmed };
    if address.contains(is_space) {
        // Text with spaces is a search, unless it starts with a name of this computer or with an
        // IP address and a port, and goes on with a path, a query or a fragment.
        if let Some(found) = HOST_BEFORE_PATH.captures(address) {
            let host = found.get(1).map_or("", |host| host.as_str());
            let names = if found.get(2).is_some() {
                &ADDRESS_HOST
            } else {
                &LOCALHOST_NAME
            };
            if names.is_match(host)
                && let Ok(url) = normalize(trimmed)
            {
                return Ok(url);
            }
        }
        return Ok(fill(search, trimmed));
    }
    // Before anything reads "mailto:" as a host with credentials.
    if let Some(named) = scheme(trimmed) {
        let known = NON_WEB_SCHEMES.contains(&named.as_str());
        if known || !BARE_HOST_PORT.is_match(trimmed) {
            if named == "http:" || named == "https:" {
                return normalize(trimmed);
            }
            if known {
                return Err(error(raw, Reason::UnsupportedProtocol, Some(named)));
            }
            // An unknown beginning such as "std::vector" is text, not a scheme.
            return Ok(fill(search, trimmed));
        }
    }
    if !relative && BARE_EMAIL.is_match(address) {
        let local = Url::parse(&format!("https://{address}"))
            .is_ok_and(|url| url.host_str().is_some_and(is_this_computer));
        if !local {
            return Ok(fill(search, trimmed));
        }
    }
    let authority = address.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = USER.replace(authority, "");
    let host = PORT.replace(&authority, "");
    if (host.len() < authority.len() || ADDRESS_HOST.is_match(&host) || DOTTED.is_match(&host))
        && let Ok(url) = normalize(trimmed)
    {
        return Ok(url);
    }
    Ok(fill(search, trimmed))
}

const DUCKDUCKGO: &str = "https://duckduckgo.com/?q=%s";

/// The address of the chosen search, `%s` standing for the words. A custom one that cannot work
/// gives DuckDuckGo, so that words in the address bar always search.
#[must_use]
pub fn search_template(engine: BrowserSearchEngine, custom: &str) -> String {
    match engine {
        BrowserSearchEngine::Duckduckgo => DUCKDUCKGO,
        BrowserSearchEngine::Google => "https://www.google.com/search?q=%s",
        BrowserSearchEngine::Bing => "https://www.bing.com/search?q=%s",
        BrowserSearchEngine::Brave => "https://search.brave.com/search?q=%s",
        BrowserSearchEngine::Kagi => "https://kagi.com/search?q=%s",
        BrowserSearchEngine::Ecosia => "https://www.ecosia.org/search?q=%s",
        BrowserSearchEngine::Custom => {
            let custom = custom.trim_matches(is_space);
            if is_search_template(custom) {
                custom
            } else {
                DUCKDUCKGO
            }
        }
    }
    .to_owned()
}

/// Whether a custom search is a web address with `%s` where the words go. In the host or the
/// credentials they would never reach a search page.
#[must_use]
pub fn is_search_template(template: &str) -> bool {
    if !template.contains("%s") {
        return false;
    }
    let read = |word: &str| {
        let url = Url::parse(&fill(template, word)).ok()?;
        let web = matches!(url.scheme(), "http" | "https");
        // Two words reach different authorities only when `%s` stands before the path.
        web.then(|| url[..url::Position::BeforePath].to_owned())
    };
    let first = read("a");
    first.is_some() && first == read("b")
}

fn fill(template: &str, words: &str) -> String {
    template.replace("%s", &encode_component(words))
}

/// JavaScript's `encodeURIComponent`.
#[must_use]
pub fn encode_component(text: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_compiles() {
        compile_all();
    }

    #[test]
    fn addresses_are_read_as_today() {
        #[derive(serde::Deserialize)]
        struct Case {
            input: String,
            normalized: serde_json::Value,
            resolved: serde_json::Value,
        }
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../tests/fixtures/addresses.json")).unwrap();
        assert!(cases.len() > 60);
        let told = |answer: Result<String, AddressError>| match answer {
            Ok(url) => serde_json::json!({ "url": url }),
            Err(error) => serde_json::json!({ "error": error.to_string() }),
        };
        let mut different = Vec::new();
        for case in cases {
            for (name, actual, expected) in [
                ("normalize", told(normalize(&case.input)), case.normalized),
                (
                    "resolve",
                    told(resolve(&case.input, DUCKDUCKGO)),
                    case.resolved,
                ),
            ] {
                if actual != expected {
                    different.push(format!("{name} {:?}: {actual} not {expected}", case.input));
                }
            }
        }
        assert!(different.is_empty(), "{}", different.join("\n"));
    }

    #[test]
    fn an_address_that_leads_nowhere_else_is_known() {
        for here in [
            "http://localhost:5173/a",
            "127.0.0.1:80",
            "http://app.localhost",
            "http://[::1]:9/",
        ] {
            assert!(stays_on_computer(here), "{here}");
        }
        for there in [
            "https://example.com/localhost",
            "http://192.168.0.2:5173",
            "mailto:a@localhost",
            "",
        ] {
            assert!(!stays_on_computer(there), "{there}");
        }
    }

    #[test]
    fn a_custom_search_keeps_the_words_out_of_the_host() {
        assert!(is_search_template("https://search.example/?q=%s"));
        assert!(is_search_template("http://localhost:8080/find/%s"));
        for refused in [
            "https://search.example/",
            "https://%s.example/",
            "https://%s@search.example/",
            "file:///%s",
            "%s",
        ] {
            assert!(!is_search_template(refused), "{refused}");
            assert_eq!(
                search_template(BrowserSearchEngine::Custom, refused),
                DUCKDUCKGO
            );
        }
    }
}
