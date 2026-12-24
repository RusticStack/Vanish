//! The icons of the user's MCP servers, as small data URLs: a client loads nothing from servers
//! nobody chose.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::header::{CONTENT_TYPE, LOCATION};

use super::http::{Client, destination};

/// Every icon travels with each listing.
const MAX_BYTES: usize = 24 * 1024;
const MAX_REDIRECTS: usize = 2;
const PATIENCE: Duration = Duration::from_secs(4);
const FOUND: Duration = Duration::from_secs(6 * 60 * 60);
const MISSING: Duration = Duration::from_secs(10 * 60);

/// By the address they were looked for at.
#[derive(Default)]
pub(super) struct Favicons(Mutex<HashMap<String, (Instant, Option<String>)>>);

impl Favicons {
    /// The icon of the server's own site. Asks only where Vanish would ask the server itself.
    pub(super) async fn of(&self, client: &Client, address: &str) -> Option<String> {
        let mut url = destination(address)?;
        url.set_path("/favicon.ico");
        url.set_query(None);
        url.set_fragment(None);
        let key = url.to_string();
        {
            let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            known.retain(|_, (since, icon)| {
                since.elapsed() < if icon.is_some() { FOUND } else { MISSING }
            });
            if let Some((_, icon)) = known.get(&key) {
                return icon.clone();
            }
        }
        let client = client.get().ok()?;
        let icon = tokio::time::timeout(PATIENCE, image(&client, url)).await;
        let icon = icon.ok().flatten();
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.insert(key, (Instant::now(), icon.clone()));
        icon
    }
}

async fn image(client: &reqwest::Client, mut url: reqwest::Url) -> Option<String> {
    for _ in 0..=MAX_REDIRECTS {
        let mut answer = client.get(url.clone()).send().await.ok()?;
        let header = |name| answer.headers().get(name)?.to_str().ok();
        if answer.status().is_redirection() {
            // Another site's name could stand for a private address.
            let next = url.join(header(LOCATION)?).ok()?;
            if next.origin() != url.origin() {
                return None;
            }
            url = next;
            continue;
        }
        let kind = header(CONTENT_TYPE).unwrap_or_default();
        let kind = kind.split(';').next().unwrap_or_default().trim();
        let kind = match kind.to_ascii_lowercase() {
            kind if kind.starts_with("image/") => kind,
            kind if kind.is_empty() || kind == "application/octet-stream" => {
                "image/x-icon".to_owned()
            }
            _ => return None,
        };
        if !answer.status().is_success() {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = answer.chunk().await.ok()? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > MAX_BYTES {
                return None;
            }
        }
        return (!bytes.is_empty())
            .then(|| format!("data:{kind};base64,{}", STANDARD.encode(&bytes)));
    }
    None
}
