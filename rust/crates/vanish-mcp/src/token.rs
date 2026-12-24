//! The token that says which chat a call comes from. It is not a login: it only names the chat,
//! so nothing about it is stored. It carries the chat and its provider, signed with a key of this
//! run of the server.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest as _, Sha256};
use vanish_contracts::{ProviderInstanceId, ThreadId};

use crate::elsewhere::Visitor;

/// Whose call it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub thread_id: ThreadId,
    /// The provider the session was started with. The chat may have moved to another since.
    pub instance_id: ProviderInstanceId,
}

/// Who calls the tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asker {
    /// An agent in a chat, by the token of its session.
    Chat(Origin),
    /// A program Vanish did not start, which has no chat. The session is the one `initialize`
    /// gave it, or empty.
    Outside { session: String },
    /// An agent in a chat on another computer of the user, or a program from outside there.
    Visitor(Box<Visitor>),
}

impl Asker {
    #[must_use]
    pub fn chat(&self) -> Option<&Origin> {
        match self {
            Self::Chat(origin) => Some(origin),
            Self::Outside { .. } | Self::Visitor(_) => None,
        }
    }

    #[must_use]
    pub fn visitor(&self) -> Option<&Visitor> {
        match self {
            Self::Visitor(visitor) => Some(visitor),
            Self::Chat(_) | Self::Outside { .. } => None,
        }
    }
}

pub struct Tokens {
    key: [u8; 32],
    /// Sets the ids of repeated calls apart from those of an earlier run of the server.
    run: String,
}

impl Tokens {
    /// # Errors
    /// When the system gives no random bytes.
    pub fn new() -> Result<Self, getrandom::Error> {
        let mut key = [0; 32];
        getrandom::fill(&mut key)?;
        let mut run = [0; 9];
        getrandom::fill(&mut run)?;
        Ok(Self {
            key,
            run: URL_SAFE_NO_PAD.encode(run),
        })
    }

    /// For tests that compare ids with a recording.
    #[must_use]
    pub fn fixed(run: &str) -> Self {
        Self {
            key: [7; 32],
            run: run.to_owned(),
        }
    }

    /// What repeated calls of one chat, or of one outside program, are told apart by
    /// (`requestNamespace`).
    #[must_use]
    pub fn namespace(&self, asker: &Asker) -> String {
        match asker {
            Asker::Chat(origin) => format!("{}:{}", self.run, origin.thread_id),
            Asker::Outside { session } => format!("{}:outside:{session}", self.run),
            // It names the run of the server that asks. One of this server's would let a
            // repeated call start its work again after a restart here.
            Asker::Visitor(visitor) => {
                format!("from:{}:{}", visitor.environment_id, visitor.namespace)
            }
        }
    }

    fn sign(&self, payload: &str) -> String {
        let inner = Sha256::new()
            .chain_update(self.key)
            .chain_update(payload.as_bytes())
            .finalize();
        let outer = Sha256::new()
            .chain_update(self.key)
            .chain_update(inner)
            .finalize();
        URL_SAFE_NO_PAD.encode(outer)
    }

    #[must_use]
    pub fn issue(&self, origin: &Origin) -> String {
        let payload =
            URL_SAFE_NO_PAD.encode(format!("{}\n{}", origin.thread_id, origin.instance_id));
        let signature = self.sign(&payload);
        format!("{payload}.{signature}")
    }

    #[must_use]
    pub fn read(&self, token: &str) -> Option<Origin> {
        let (payload, signature) = token.split_once('.')?;
        let expected = self.sign(payload);
        let differ = expected.len() ^ signature.len()
            | expected
                .bytes()
                .zip(signature.bytes())
                .fold(0, |seen, (a, b)| seen | usize::from(a ^ b));
        if differ != 0 {
            return None;
        }
        let text = String::from_utf8(URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
        let (thread, instance) = text.split_once('\n')?;
        Some(Origin {
            thread_id: ThreadId::new(thread).ok()?,
            instance_id: ProviderInstanceId::new(instance).ok()?,
        })
    }
}
