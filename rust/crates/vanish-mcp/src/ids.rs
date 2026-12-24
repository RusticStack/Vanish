//! Ids an agent's request keys give. The same key from the same chat gives the same command id,
//! and the dispatcher runs a command id once: a repeated call cannot start a second agent.

use std::fmt::Write as _;

use serde_json::json;
use sha2::{Digest as _, Sha256};
use vanish_contracts::{CommandId, MessageId, ThreadId};

use crate::error::Failure;

/// `encodeURIComponent`.
#[must_use]
pub fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            // Writing to a string cannot fail.
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// A new random id.
#[must_use]
pub fn uuid() -> String {
    let mut bytes = [0; 16];
    // Without randomness the time still keeps two ids apart.
    if getrandom::fill(&mut bytes).is_err() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        bytes = now.to_be_bytes();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex(&bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

#[must_use]
pub fn sha256(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

/// A made id is refused only when it is blank, which none is.
pub(crate) fn made<T, E: std::fmt::Display>(id: Result<T, E>) -> Result<T, Failure> {
    id.map_err(|error| Failure::internal(&error))
}

/// The ids of one call: made of the caller's namespace and the key it gave, or a random key.
#[derive(Debug, Clone)]
pub struct Keys {
    namespace: String,
    pub key: String,
}

impl Keys {
    #[must_use]
    pub fn new(namespace: String, key: Option<&str>) -> Self {
        Self {
            namespace,
            key: key.map_or_else(uuid, str::to_owned),
        }
    }

    fn parts(&self, kind: &str, more: &[&str]) -> String {
        let mut id = format!("{kind}:mcp:{}", encoded(&self.namespace));
        for part in more {
            id.push(':');
            id.push_str(&encoded(part));
        }
        id
    }

    pub fn command(&self, operation: &str) -> Result<CommandId, Failure> {
        made(CommandId::new(
            self.parts("command", &[operation, &self.key]),
        ))
    }

    /// A change of a chat's own data.
    pub fn metadata(&self, thread: &ThreadId, action: &str) -> Result<CommandId, Failure> {
        made(CommandId::new(self.parts(
            "command",
            &["thread-update", thread.as_str(), action, &self.key],
        )))
    }

    pub fn command_at(&self, operation: &str, index: usize) -> Result<CommandId, Failure> {
        let index = index.to_string();
        made(CommandId::new(
            self.parts("command", &[operation, &self.key, &index]),
        ))
    }

    pub fn thread_at(&self, index: usize) -> Result<ThreadId, Failure> {
        made(ThreadId::new(
            self.parts("thread", &[&self.key, &index.to_string()]),
        ))
    }

    pub fn message_at(&self, index: usize) -> Result<MessageId, Failure> {
        made(MessageId::new(
            self.parts("message", &[&self.key, &index.to_string()]),
        ))
    }

    pub fn message(&self, operation: &str) -> Result<MessageId, Failure> {
        made(MessageId::new(
            self.parts("message", &[operation, &self.key]),
        ))
    }

    /// A short id for a launch, whose folder is named after it.
    pub fn launch(&self) -> Result<CommandId, Failure> {
        let pair = json!([self.namespace, self.key]).to_string();
        made(CommandId::new(format!("mcp:launch:{}", sha256(&pair))))
    }
}

/// The id of a command nobody repeats.
pub fn new_command() -> Result<CommandId, Failure> {
    made(CommandId::new(format!("mcp:{}", uuid())))
}
