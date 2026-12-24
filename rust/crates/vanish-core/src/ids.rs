//! Ids (`IdAllocator.ts`): the random source behind [`IdSource`], and the ids derived from
//! other ids, which are the same every time. Pure: no clock, no global random source. Package A.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest as _, Sha256};
use vanish_contracts::{
    CommandId, MessageId, NodeId, ProviderDriverKind, ProviderInstanceId, ProviderSessionId,
    ProviderThreadId, ProviderTurnId, RunAttemptId, RunId, RuntimeRequestId, ThreadId, TurnItemId,
};

use crate::model::{Clock, IdRequest, IdSource};

/// The live id source. Event ids are time ordered, so new index entries stay together.
pub struct RandomIds {
    clock: Arc<dyn Clock>,
    /// Millisecond and counter of the last event id, so that ids of one millisecond stay ordered.
    last: Mutex<(u64, u16)>,
}

impl RandomIds {
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            last: Mutex::new((0, 0)),
        }
    }

    fn uuid_v7(&self) -> String {
        let now = u64::try_from(self.clock.now().epoch_millis()).unwrap_or(0);
        let (millis, counter) = {
            let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            if now > last.0 {
                *last = (now, 0);
            } else if last.1 < 0x0fff {
                last.1 += 1;
            } else {
                *last = (last.0 + 1, 0);
            }
            *last
        };
        let mut bytes = random_bytes();
        bytes[..6].copy_from_slice(&millis.to_be_bytes()[2..]);
        let [high, low] = counter.to_be_bytes();
        bytes[6] = 0x70 | high;
        bytes[7] = low;
        bytes[8] = 0x80 | (bytes[8] & 0x3f);
        uuid_text(&bytes)
    }
}

fn random_bytes() -> [u8; 16] {
    let mut bytes = [0; 16];
    // Without the system's randomness no id can be trusted, and nothing else works either.
    #[allow(clippy::expect_used)]
    getrandom::fill(&mut bytes).expect("the system has no random numbers");
    bytes
}

pub(crate) fn uuid_v4() -> String {
    let mut bytes = random_bytes();
    bytes[6] = 0x40 | (bytes[6] & 0x0f);
    bytes[8] = 0x80 | (bytes[8] & 0x3f);
    uuid_text(&bytes)
}

fn uuid_text(bytes: &[u8; 16]) -> String {
    let mut text = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// `encodeURIComponent`.
fn encode_part(part: &str, out: &mut String) {
    for byte in part.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
}

pub(crate) fn encoded(part: &str) -> String {
    let mut encoded = String::new();
    encode_part(part, &mut encoded);
    encoded
}

/// A native id of one provider instance: two accounts can know the same native session.
pub(crate) fn instance_scoped(instance: &ProviderInstanceId, native_id: &str) -> String {
    format!(
        "provider-instance:{}:{native_id}",
        encoded(instance.as_str())
    )
}

/// `joinId`: the prefix and the encoded parts, separated by colons.
fn join(prefix: &str, parts: &[&str]) -> String {
    let mut id = prefix.to_owned();
    for part in parts {
        id.push(':');
        encode_part(part, &mut id);
    }
    id
}

/// The first 22 characters of the base64url SHA-256.
fn compact_digest(key: &str) -> String {
    let mut digest = URL_SAFE_NO_PAD.encode(Sha256::digest(key.as_bytes()));
    digest.truncate(22);
    digest
}

/// Every id made here has a prefix, so none is blank or has outer space, which is all the id
/// types refuse.
macro_rules! id {
    ($type:ident, $text:expr) => {{
        #[allow(clippy::expect_used)]
        $type::new($text).expect("a prefixed id is valid")
    }};
}

impl IdSource for RandomIds {
    fn allocate(&self, request: IdRequest<'_>) -> String {
        // The parts, then a random uuid (or nothing for the ids that are the same every time).
        let random = |prefix: &str, parts: &[&str]| {
            let uuid = uuid_v4();
            let mut all = parts.to_vec();
            all.push(&uuid);
            join(prefix, &all)
        };
        match request {
            IdRequest::Command {
                fixture_name,
                command_name,
            } => random("command", &["fixture", fixture_name, command_name]),
            IdRequest::Event => format!("event:{}", self.uuid_v7()),
            IdRequest::RawEvent {
                provider_session_id,
                method,
            } => {
                let mut parts = vec!["provider-session", provider_session_id.as_str()];
                if let Some(method) = method {
                    parts.extend(["method", method]);
                }
                random("raw-event", &parts)
            }
            IdRequest::Project { fixture_name } => random("project", &["fixture", fixture_name]),
            // `randomUUID()`: a thread taken out of a group never rejoins the ones left there.
            IdRequest::ThreadGroup => uuid_v4(),
            IdRequest::Thread {
                fixture_name,
                project_id,
            } => {
                let mut parts = Vec::new();
                if let Some(fixture_name) = fixture_name {
                    parts.extend(["fixture", fixture_name]);
                }
                if let Some(project_id) = project_id {
                    parts.extend(["project", project_id.as_str()]);
                }
                random("thread", &parts)
            }
            IdRequest::Message { thread_id, ordinal } => random(
                "message",
                &[
                    "thread",
                    thread_id.as_str(),
                    "ordinal",
                    &ordinal.to_string(),
                ],
            ),
            IdRequest::ProviderSession {
                provider_instance_id,
                thread_id,
            } => random(
                "provider-session",
                &[
                    "provider-instance",
                    provider_instance_id.as_str(),
                    "thread",
                    thread_id.as_str(),
                ],
            ),
            IdRequest::RuntimeRequest {
                driver,
                provider_turn_id,
                native_request_id,
            } => {
                let mut parts = vec!["provider", driver.as_str()];
                if let Some(turn) = provider_turn_id {
                    parts.extend(["provider-turn", turn.as_str()]);
                }
                if let Some(native) = native_request_id {
                    parts.extend(["native-request", native]);
                }
                random("runtime-request", &parts)
            }
            IdRequest::CheckpointScope { thread_id, name } => join(
                "checkpoint-scope",
                &["thread", thread_id.as_str(), "name", name],
            ),
            IdRequest::Checkpoint {
                checkpoint_scope_id,
                name,
            } => join(
                "checkpoint",
                &["scope", checkpoint_scope_id.as_str(), "name", name],
            ),
            IdRequest::ContextHandoff {
                thread_id,
                from_provider_instance_id,
                to_provider_instance_id,
            } => random(
                "context-handoff",
                &[
                    "thread",
                    thread_id.as_str(),
                    "from-provider-instance",
                    from_provider_instance_id.as_str(),
                    "to-provider-instance",
                    to_provider_instance_id.as_str(),
                ],
            ),
            IdRequest::ContextTransfer {
                source_thread_id,
                target_thread_id,
                transfer_type,
            } => random(
                "context-transfer",
                &[
                    "type",
                    transfer_type,
                    "source-thread",
                    source_thread_id.as_str(),
                    "target-thread",
                    target_thread_id.as_str(),
                ],
            ),
            IdRequest::Plan {
                thread_id,
                run_id,
                driver,
            } => {
                let mut parts = vec!["thread", thread_id.as_str(), "provider", driver.as_str()];
                if let Some(run_id) = run_id {
                    parts.extend(["run", run_id.as_str()]);
                }
                random("plan", &parts)
            }
        }
    }
}

/// `<prefix>:provider:<driver>[:provider-instance:<instance>]:native-thread:<id>`.
fn native_thread(
    prefix: &str,
    driver: &ProviderDriverKind,
    provider_instance_id: Option<&ProviderInstanceId>,
    native_thread_id: &str,
) -> String {
    let mut parts = vec!["provider", driver.as_str()];
    if let Some(instance) = provider_instance_id {
        parts.extend(["provider-instance", instance.as_str()]);
    }
    parts.extend(["native-thread", native_thread_id]);
    join(prefix, &parts)
}

#[must_use]
pub fn thread_from_provider_thread(
    driver: &ProviderDriverKind,
    provider_instance_id: Option<&ProviderInstanceId>,
    native_thread_id: &str,
) -> ThreadId {
    id!(
        ThreadId,
        native_thread("thread", driver, provider_instance_id, native_thread_id)
    )
}

/// Hashed: agents quote these ids back to tools.
#[must_use]
pub fn subagent_thread(
    driver: &ProviderDriverKind,
    provider_instance_id: Option<&ProviderInstanceId>,
    native_thread_id: &str,
) -> ThreadId {
    let long = native_thread("thread", driver, provider_instance_id, native_thread_id);
    let mut id = "thread:subagent:".to_owned();
    for byte in &Sha256::digest(long.as_bytes())[..8] {
        let _ = write!(id, "{byte:02x}");
    }
    id!(ThreadId, id)
}

/// `derive.providerSession`.
#[must_use]
pub fn shared_provider_session(provider_instance_id: &ProviderInstanceId) -> ProviderSessionId {
    id!(
        ProviderSessionId,
        join(
            "provider-session",
            &["provider-instance", provider_instance_id.as_str(), "shared"]
        )
    )
}

#[must_use]
pub fn delegated_task_node(command_id: &CommandId) -> NodeId {
    id!(
        NodeId,
        join("node", &["delegated-task", command_id.as_str()])
    )
}

#[must_use]
pub fn delegated_task_thread(command_id: &CommandId) -> ThreadId {
    id!(
        ThreadId,
        join("thread", &["delegated-task", command_id.as_str()])
    )
}

#[must_use]
pub fn delegated_task_message(command_id: &CommandId) -> MessageId {
    id!(
        MessageId,
        join("message", &["delegated-task", command_id.as_str()])
    )
}

#[must_use]
pub fn delegated_task_turn_item(command_id: &CommandId) -> TurnItemId {
    id!(
        TurnItemId,
        join("turn-item", &["delegated-task", command_id.as_str()])
    )
}

#[must_use]
pub fn created_thread_turn_item(command_id: &CommandId) -> TurnItemId {
    id!(
        TurnItemId,
        join("turn-item", &["created-thread", command_id.as_str()])
    )
}

#[must_use]
pub fn run(thread_id: &ThreadId, ordinal: u64) -> RunId {
    id!(
        RunId,
        join(
            "run",
            &[
                "thread",
                thread_id.as_str(),
                "ordinal",
                &ordinal.to_string()
            ]
        )
    )
}

#[must_use]
pub fn run_attempt(run_id: &RunId, attempt_ordinal: u64) -> RunAttemptId {
    id!(
        RunAttemptId,
        join(
            "run-attempt",
            &[
                &compact_digest(run_id.as_str()),
                &attempt_ordinal.to_string()
            ]
        )
    )
}

#[must_use]
pub fn root_node(run_id: &RunId) -> NodeId {
    id!(
        NodeId,
        join("node", &["run", &compact_digest(run_id.as_str())])
    )
}

#[must_use]
pub fn root_node_attempt(run_id: &RunId, attempt_ordinal: u64) -> NodeId {
    id!(
        NodeId,
        join(
            "node",
            &[
                "run",
                &compact_digest(run_id.as_str()),
                &attempt_ordinal.to_string()
            ]
        )
    )
}

#[must_use]
pub fn user_turn_item(message_id: &MessageId) -> TurnItemId {
    id!(
        TurnItemId,
        join("turn-item", &["message", message_id.as_str()])
    )
}

#[must_use]
pub fn run_signal_turn_item(run_id: &RunId, signal: &str) -> TurnItemId {
    id!(
        TurnItemId,
        join("turn-item", &["run", run_id.as_str(), "signal", signal])
    )
}

#[must_use]
pub fn pending_provider_thread(
    driver: &ProviderDriverKind,
    attempt_id: &RunAttemptId,
) -> ProviderThreadId {
    let key = join("pending", &[driver.as_str(), attempt_id.as_str()]);
    id!(
        ProviderThreadId,
        format!("provider-thread:{}", compact_digest(&key))
    )
}

#[must_use]
pub fn provider_thread(
    driver: &ProviderDriverKind,
    provider_instance_id: Option<&ProviderInstanceId>,
    native_thread_id: &str,
) -> ProviderThreadId {
    id!(
        ProviderThreadId,
        native_thread(
            "provider-thread",
            driver,
            provider_instance_id,
            native_thread_id
        )
    )
}

#[must_use]
pub fn reimported_provider_thread(
    provider_thread_id: &ProviderThreadId,
    thread_id: &ThreadId,
) -> ProviderThreadId {
    id!(
        ProviderThreadId,
        join(
            "provider-thread",
            &["reimport", thread_id.as_str(), provider_thread_id.as_str()]
        )
    )
}

#[must_use]
pub fn provider_turn(driver: &ProviderDriverKind, native_turn_id: &str) -> ProviderTurnId {
    id!(
        ProviderTurnId,
        join(
            "provider-turn",
            &["provider", driver.as_str(), "native-turn", native_turn_id]
        )
    )
}

fn native_item(prefix: &str, driver: &ProviderDriverKind, native_item_id: &str) -> String {
    join(
        prefix,
        &["provider", driver.as_str(), "native-item", native_item_id],
    )
}

#[must_use]
pub fn node_from_provider_item(driver: &ProviderDriverKind, native_item_id: &str) -> NodeId {
    id!(NodeId, native_item("node", driver, native_item_id))
}

#[must_use]
pub fn message_from_provider_item(driver: &ProviderDriverKind, native_item_id: &str) -> MessageId {
    id!(MessageId, native_item("message", driver, native_item_id))
}

#[must_use]
pub fn turn_item_from_provider_item(
    driver: &ProviderDriverKind,
    native_item_id: &str,
) -> TurnItemId {
    id!(TurnItemId, native_item("turn-item", driver, native_item_id))
}

#[must_use]
pub fn approval_node(request_id: &RuntimeRequestId) -> NodeId {
    id!(
        NodeId,
        join("node", &["runtime-request", request_id.as_str()])
    )
}

#[must_use]
pub fn approval_turn_item(request_id: &RuntimeRequestId) -> TurnItemId {
    id!(
        TurnItemId,
        join("turn-item", &["runtime-request", request_id.as_str()])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values from the TypeScript `derive`.
    #[test]
    fn derived_ids_match_the_typescript() {
        let driver = ProviderDriverKind::new("codex").unwrap();
        let instance = ProviderInstanceId::new("codex").unwrap();
        let thread = ThreadId::new("thread:a b/ç").unwrap();
        let run_id = run(&thread, 2);
        assert_eq!(
            run_id.as_str(),
            "run:thread:thread%3Aa%20b%2F%C3%A7:ordinal:2"
        );
        assert_eq!(
            thread_from_provider_thread(&driver, Some(&instance), "n'1").as_str(),
            "thread:provider:codex:provider-instance:codex:native-thread:n'1"
        );
    }
}
