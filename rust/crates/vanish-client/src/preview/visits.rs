//! The pages the user opened, for the empty browser's list.

use url::Url;
use vanish_preview_wire::address::{is_this_computer, normalize};

/// Longer addresses carry data, not a place to come back to.
const MAX_URL: usize = 2048;

/// An address as the list keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    /// Without a name and a password.
    pub url: String,
    /// The same for every name of this computer: two addresses with one key are one place.
    pub key: String,
    /// How it is shown.
    pub label: String,
}

/// The place an address stands for; none when it is no web page.
#[must_use]
pub fn visit(address: &str) -> Option<Visit> {
    let mut url = Url::parse(&normalize(address).ok()?).ok()?;
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    if url.as_str().len() > MAX_URL {
        return None;
    }
    let host = url.host_str()?.to_owned();
    let mut place = url.clone();
    if is_this_computer(&host) || matches!(host.as_str(), "0.0.0.0" | "[::]") {
        place.set_host(Some("localhost")).ok()?;
    }
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let path = if url.path() == "/" { "" } else { url.path() };
    let query = url
        .query()
        .map(|query| format!("?{query}"))
        .unwrap_or_default();
    let fragment = url
        .fragment()
        .map(|name| format!("#{name}"))
        .unwrap_or_default();
    Some(Visit {
        label: format!("{host}{port}{path}{query}{fragment}"),
        key: place.into(),
        url: url.into(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn one_place_has_one_key_and_keeps_no_password() {
        let held = visit("http://ann:secret@127.0.0.1:5173/a?b=c#d").unwrap();
        assert_eq!(held.url, "http://127.0.0.1:5173/a?b=c#d");
        assert_eq!(held.label, "127.0.0.1:5173/a?b=c#d");
        assert_eq!(held.key, visit("localhost:5173/a?b=c#d").unwrap().key);
        assert_eq!(visit("https://example.com").unwrap().label, "example.com");
        assert_eq!(visit("file:///c:/x"), None);
        assert_eq!(
            visit(&format!("https://example.com/{}", "a".repeat(MAX_URL))),
            None
        );
    }
}
