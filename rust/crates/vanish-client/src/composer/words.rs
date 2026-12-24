//! Sentences the server wrote, as this app says them.

use crate::CommandError;

/// A sentence of the server under the name of this app. Only for the server's own words: what an
/// agent or the user wrote is shown as it is.
pub(super) fn server_words(text: &str) -> String {
    text.replace("T3 Code", "Vanish")
        .replace("T3 Connect", "Vanish Connect")
        .replace("T3 server", "Vanish server")
        .replace("T3 thread", "chat")
}

/// Why something failed, for the user.
#[must_use]
pub fn error_text(error: &CommandError) -> String {
    server_words(&error.to_string())
}
