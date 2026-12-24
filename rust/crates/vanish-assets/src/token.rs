//! The same signed tokens as `vanish_workspace::signer`, for the kinds of asset only this
//! crate knows: `base64url(claims).base64url(tag)`.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit as _, Mac as _};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use vanish_contracts::{ThreadId, TurnItemId};

use crate::revisions::Page;

#[derive(Clone)]
pub(crate) struct Tokens(Option<Hmac<Sha256>>);

/// What this crate reads out of a token before the workspace's assets do.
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
    /// Issued by `vanish_workspace::assets`: an HTML page and what lies beside it.
    WorkspaceFile {
        workspace_root: String,
        base_relative_path: String,
        entry_file_name: String,
        expires_at: u64,
    },
    #[serde(other)]
    Other,
}

impl Claims {
    /// The page of a workspace token, and the folder its files are named from.
    pub(crate) fn page(self) -> Option<(Page, String)> {
        let Self::WorkspaceFile {
            workspace_root: root,
            base_relative_path: base,
            entry_file_name,
            ..
        } = self
        else {
            return None;
        };
        let folder = if base == "." {
            String::new()
        } else {
            format!("{base}/")
        };
        let entry = format!("{folder}{entry_file_name}");
        Some((Page { root, entry }, folder))
    }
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
        match claims {
            Claims::ToolOutputImage { expires_at, .. }
            | Claims::WorkspaceFile { expires_at, .. }
                if expires_at <= now_ms =>
            {
                None
            }
            claims => Some(claims),
        }
    }
}
