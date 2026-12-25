//! The same signed tokens as `vanish_workspace::signer`, for the kind of asset only this crate
//! knows: `base64url(claims).base64url(tag)`.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit as _, Mac as _};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use vanish_contracts::{ThreadId, TurnItemId};

#[derive(Clone)]
pub(crate) struct Tokens(Option<Hmac<Sha256>>);

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Claims {
    ToolOutputImage {
        thread_id: ThreadId,
        item_id: TurnItemId,
        index: usize,
        expires_at: u64,
    },
}

impl Tokens {
    pub(crate) fn new(key: &[u8]) -> Self {
        // HMAC takes a key of any length, so this is always `Some`.
        Self(Hmac::<Sha256>::new_from_slice(key).ok())
    }

    pub(crate) fn issue(&self, claims: &Claims) -> Option<String> {
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).ok()?);
        let mut mac = self.0.clone()?;
        mac.update(payload.as_bytes());
        let tag = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        Some(format!("{payload}.{tag}"))
    }

    /// The claims of a token signed with this key and still in date.
    pub(crate) fn verify(&self, token: &str, now_ms: u64) -> Option<Claims> {
        let (payload, tag) = token.split_once('.')?;
        let mut mac = self.0.clone()?;
        mac.update(payload.as_bytes());
        mac.verify_slice(&URL_SAFE_NO_PAD.decode(tag).ok()?).ok()?;
        let claims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
        let Claims::ToolOutputImage { expires_at, .. } = &claims;
        (*expires_at > now_ms).then_some(claims)
    }
}
