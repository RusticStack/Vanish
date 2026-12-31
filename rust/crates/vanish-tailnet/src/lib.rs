//! Whether and how this process may ask Tailscale, and which computers the owner has in it.

pub mod computers;
pub mod discovery;

use std::ffi::OsString;
use std::path::PathBuf;

/// Lets a process use Tailscale that otherwise would not when it is `1`.
pub const VARIABLE: &str = "VANISH_TAILNET";
/// `1` for a process of any build that works with the replay agent alone.
const REPLAY: &str = "VANISH_REPLAY";

fn allowed(development: bool, variable: impl Fn(&str) -> Option<OsString>) -> bool {
    let is_set = |name| variable(name).is_some_and(|value| value == "1");
    is_set(VARIABLE) || !(development || is_set(REPLAY))
}

/// The `tailscale` program. `None` in a development build and with the replay agent alone, unless
/// they were allowed to use it: the tailnet of whoever tests is not there for the test.
#[must_use]
pub fn program() -> Option<PathBuf> {
    allowed(cfg!(debug_assertions), |name| std::env::var_os(name)).then(installed)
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
    fn a_test_needs_to_be_told_in_every_build() {
        let with = |development, set: &[(&str, &str)]| {
            allowed(development, |name| {
                let found = set.iter().find(|(key, _)| *key == name);
                found.map(|(_, value)| (*value).into())
            })
        };
        assert!(!with(true, &[]));
        assert!(!with(true, &[("VANISH_TAILNET", "")]));
        assert!(!with(true, &[("VANISH_TAILNET", "0")]));
        assert!(with(true, &[("VANISH_TAILNET", "1")]));

        assert!(with(false, &[]));
        assert!(with(false, &[("VANISH_TAILNET", "0")]));
        assert!(with(false, &[("VANISH_REPLAY", "0")]));
        assert!(!with(false, &[("VANISH_REPLAY", "1")]));
        assert!(with(
            false,
            &[("VANISH_REPLAY", "1"), ("VANISH_TAILNET", "1")]
        ));
    }
}
