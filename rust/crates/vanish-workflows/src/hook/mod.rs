//! Requests to a webhook URL: what is checked before anything runs.

pub mod filter;
pub mod template;

use std::sync::LazyLock;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit as _, Mac as _};
use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use vanish_contracts as wire;

/// A request as a task or workflow reads it. Header names are lowercase and there is no cookie.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub method: String,
    /// The URL's path without its token.
    pub path: String,
    pub query: String,
    pub headers: IndexMap<String, String>,
    pub body_text: String,
}

pub const MAX_BODY_BYTES: usize = 1024 * 1024;
const REDACTED: &str = "[redacted]";

static CREDENTIAL_NAME: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(concat!(
        "(?i)^(authorization|proxy-authorization|cookie|set-cookie|x-vanish-relay-.*)$",
        "|token|secret|signature|key|password|auth|credential|hmac|jwt|assertion"
    ))
    .ok()
});

fn is_credential(name: &str) -> bool {
    CREDENTIAL_NAME.as_ref().is_none_or(|r| r.is_match(name))
}

pub fn redact_headers(headers: &IndexMap<String, String>) -> IndexMap<String, String> {
    headers
        .iter()
        .map(|(name, value)| {
            let value = if is_credential(name) { REDACTED } else { value };
            (name.clone(), value.to_owned())
        })
        .collect()
}

pub fn redact_query(query: &str) -> String {
    query
        .split('&')
        .map(|part| match part.split_once('=') {
            Some((name, _)) => {
                let decoded = form_urlencoded::parse(name.as_bytes())
                    .next()
                    .map(|(name, _)| name.into_owned())
                    .unwrap_or_default();
                if is_credential(&decoded) {
                    format!("{name}={REDACTED}")
                } else {
                    part.to_owned()
                }
            }
            None => part.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("&")
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

pub fn sha256_hex(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

/// Compares hashes, so the time taken says nothing about either text.
pub fn same_secret(a: &str, b: &str) -> bool {
    let (a, b) = (Sha256::digest(a.as_bytes()), Sha256::digest(b.as_bytes()));
    a.iter().zip(b.iter()).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

/// Whether the request carries the sender's HMAC-SHA256 of exactly these body bytes.
pub fn verify_signature(
    signature: &wire::ScheduledTaskWebhookSignature,
    secret: &str,
    headers: &IndexMap<String, String>,
    body: &[u8],
) -> bool {
    let Some(received) = headers.get(&signature.header.to_lowercase()) else {
        return false;
    };
    let value = received.trim();
    let prefix = &signature.prefix;
    let Some((start, candidate)) = value.split_at_checked(prefix.len()) else {
        return false;
    };
    if !start.eq_ignore_ascii_case(prefix) {
        return false;
    }
    let tag = match signature.encoding {
        wire::ScheduledTaskWebhookSignatureEncoding::Hex => unhex(candidate),
        wire::ScheduledTaskWebhookSignatureEncoding::Base64 => STANDARD.decode(candidate).ok(),
    };
    let (Some(tag), Ok(mut mac)) = (tag, Hmac::<Sha256>::new_from_slice(secret.as_bytes())) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&tag).is_ok()
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    if getrandom::fill(&mut bytes).is_err() {
        // The OS generator does not fail on supported systems; a v4 UUID draws from it too.
        for chunk in bytes.chunks_mut(16) {
            chunk.copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..chunk.len()]);
        }
    }
    bytes
}

/// The secret part of a webhook URL.
pub fn new_token() -> String {
    URL_SAFE_NO_PAD.encode(random::<32>())
}

/// Marks a delivery's text in a prompt, so the text cannot close the mark itself.
pub fn new_frame_id() -> String {
    hex(&random::<6>())
}

/// JavaScript's `encodeURIComponent`.
pub fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
