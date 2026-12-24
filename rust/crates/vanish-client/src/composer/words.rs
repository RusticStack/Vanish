use crate::CommandError;

/// Why something failed, for the user.
#[must_use]
pub fn error_text(error: &CommandError) -> String {
    error.to_string()
}
