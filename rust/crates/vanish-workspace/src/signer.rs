//! HMAC-SHA256 over URL tokens: `base64url(claims).base64url(tag)`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::Sha256;

/// Signs with a key the server's secret store keeps (32 random bytes).
#[derive(Clone)]
pub struct Signer {
    mac: Option<Hmac<Sha256>>,
}

impl Signer {
    #[must_use]
    pub fn new(key: &[u8]) -> Self {
        Self {
            // HMAC takes a key of any length, so this is always `Some`.
            mac: Hmac::<Sha256>::new_from_slice(key).ok(),
        }
    }

    fn sign(&self, payload: &str) -> Option<String> {
        let mut mac = self.mac.clone()?;
        mac.update(payload.as_bytes());
        Some(URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
    }

    pub(crate) fn token(&self, claims: &impl Serialize) -> Option<String> {
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).ok()?);
        let signature = self.sign(&payload)?;
        Some(format!("{payload}.{signature}"))
    }

    /// The claims of a token this signer made. Expiry is the caller's to check.
    pub(crate) fn claims<T: DeserializeOwned>(&self, token: &str) -> Option<T> {
        let (payload, signature) = token.split_once('.')?;
        // The decoder is strict, so one tag has one spelling.
        let tag = URL_SAFE_NO_PAD.decode(signature).ok()?;
        let mut mac = self.mac.clone()?;
        mac.update(payload.as_bytes());
        mac.verify_slice(&tag).ok()?;
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()
    }
}
