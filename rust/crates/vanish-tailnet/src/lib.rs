//! Whether and how this process may ask Tailscale, and which computers the owner has in it.

pub mod computers;

use std::ffi::OsStr;
use std::path::PathBuf;

/// Lets a development build use Tailscale when it is `1`.
pub const VARIABLE: &str = "VANISH_TAILNET";

fn allowed(development: bool, variable: Option<&OsStr>) -> bool {
    !development || variable.is_some_and(|value| value == "1")
}

/// The `tailscale` program. `None` in a development build that was not allowed to use it: the
/// tailnet of whoever tests is not there for the test.
#[must_use]
pub fn program() -> Option<PathBuf> {
    allowed(
        cfg!(debug_assertions),
        std::env::var_os(VARIABLE).as_deref(),
    )
    .then(installed)
}

/// The Windows installer does not always put `tailscale` on the path.
fn installed() -> PathBuf {
    #[cfg(windows)]
    if let Some(files) = std::env::var_os("ProgramFiles") {
        let installed = PathBuf::from(files).join("Tailscale").join("tailscale.exe");
        if installed.is_file() {
            return installed;
        }
    }
    PathBuf::from("tailscale")
}

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn a_development_build_needs_to_be_told() {
        assert!(!allowed(true, None));
        assert!(!allowed(true, Some("".as_ref())));
        assert!(!allowed(true, Some("0".as_ref())));
        assert!(allowed(true, Some("1".as_ref())));
        assert!(allowed(false, None));
        assert!(allowed(false, Some("0".as_ref())));
    }
}
