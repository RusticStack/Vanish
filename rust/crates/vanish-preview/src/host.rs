//! What a Linux computer lacks to run the browser. The browser's own sandbox is never switched off:
//! where it cannot start, the user gets the command that allows it.

use std::path::Path;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use vanish_contracts::{PreviewStreamHostSetup, PreviewStreamHostSetupNeed};

/// The command of the server's program that sets this computer up, asked once with sudo.
pub const SETUP_SUBCOMMAND: &str = "browser setup";

const NO_SANDBOX: &str = "No usable sandbox";
/// What the headless shell prints when it is started sandboxed as root.
const ROOT_SANDBOX: &str = "Running as root without --no-sandbox";

/// Set on Ubuntu 23.10 and later: namespaces of ordinary users need an AppArmor profile.
const USERNS_RESTRICTION: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
pub const APPARMOR_PROFILE_PATH: &str = "/etc/apparmor.d/vanish-chrome-headless-shell";

/// Like Ubuntu's own profile for Chrome; unconfined adds nothing beyond the namespaces.
pub const APPARMOR_PROFILE: &str = "# Written by `vanish browser setup`: lets Vanish's headless browser use Chrome's sandbox.
abi <abi/4.0>,
include <tunables/global>

profile vanish-chrome-headless-shell /**/tools/chrome-headless-shell/*/*/chrome-headless-shell flags=(unconfined) {
  userns,

  include if exists <local/vanish-chrome-headless-shell>
}
";

/// The packages the browser needs. Ubuntu 24.04 and Debian 13 use some other names; the first one
/// apt knows is taken.
pub const DEBIAN_PACKAGES: &[&[&str]] = &[
    &["libnss3"],
    &["libglib2.0-0t64", "libglib2.0-0"],
    &["libatk1.0-0t64", "libatk1.0-0"],
    &["libatk-bridge2.0-0t64", "libatk-bridge2.0-0"],
    &["libatspi2.0-0t64", "libatspi2.0-0"],
    &["libdbus-1-3"],
    &["libx11-6"],
    &["libxcb1"],
    &["libxcomposite1"],
    &["libxdamage1"],
    &["libxext6"],
    &["libxfixes3"],
    &["libxrandr2"],
    &["libxkbcommon0"],
    &["libgbm1"],
    &["libasound2t64", "libasound2"],
    &["libexpat1"],
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostProblem {
    #[error(
        "This host blocks the sandbox Vanish's browser runs in (AppArmor on Ubuntu 23.10+). Run `{command}` on the host once to allow it, then try again."
    )]
    Sandbox { command: String },
    #[error(
        "This host is missing libraries Vanish's browser needs ({}). Run `{command}` on the host to install them, then try again.",
        .libraries.join(", ")
    )]
    Libraries {
        command: String,
        libraries: Vec<String>,
    },
    /// Chrome never starts its sandbox as root (crbug.com/638180); no setup changes that.
    #[error(
        "The Vanish server is running as root; Chrome's sandbox cannot start. Run Vanish as a nonroot user."
    )]
    Root,
}

impl HostProblem {
    /// What the viewer offers to do about it.
    #[must_use]
    pub fn setup(&self) -> Option<PreviewStreamHostSetup> {
        let (need, command) = match self {
            Self::Sandbox { command } => (PreviewStreamHostSetupNeed::Sandbox, command),
            Self::Libraries { command, .. } => (PreviewStreamHostSetupNeed::Libraries, command),
            Self::Root => return None,
        };
        Some(PreviewStreamHostSetup {
            need,
            command: command.clone(),
        })
    }
}

/// Why the browser did not start, from what it printed; none when the host is not the reason.
pub async fn diagnose(executable: &Path, output: &str, command: &str) -> Option<HostProblem> {
    if output.contains(ROOT_SANDBOX) || (output.contains(NO_SANDBOX) && is_root().await) {
        return Some(HostProblem::Root);
    }
    if output.contains(NO_SANDBOX) {
        return Some(HostProblem::Sandbox {
            command: command.to_owned(),
        });
    }
    if !cfg!(target_os = "linux") {
        return None;
    }
    let libraries = missing_libraries(executable).await;
    (!libraries.is_empty()).then(|| HostProblem::Libraries {
        command: command.to_owned(),
        libraries,
    })
}

pub(crate) async fn is_root() -> bool {
    cfg!(unix) && printed(Path::new("id"), &["-u"]).await.trim() == "0"
}

static LOADER_ERROR: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"error while loading shared libraries: ([^:\s]+)").ok());
static MISSING_LIBRARY: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(\S+) => not found$").ok());

fn matches(pattern: Option<&Regex>, text: &str) -> Vec<String> {
    let Some(pattern) = pattern else {
        return Vec::new();
    };
    pattern
        .captures_iter(text)
        .filter_map(|found| Some(found.get(1)?.as_str().to_owned()))
        .collect()
}

/// Asks the program itself first: ldd also names libraries that NixOS provides in its own way.
pub(crate) async fn missing_libraries(executable: &Path) -> Vec<String> {
    let refused = matches(
        LOADER_ERROR.as_ref(),
        &printed(executable, &["--version"]).await,
    );
    if refused.is_empty() {
        return refused;
    }
    let path = executable.to_string_lossy();
    let listed = matches(
        MISSING_LIBRARY.as_ref(),
        &printed(Path::new("ldd"), &[&path]).await,
    );
    if listed.is_empty() { refused } else { listed }
}

pub(crate) async fn printed(program: &Path, arguments: &[&str]) -> String {
    let output = tokio::process::Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(Duration::from_secs(5), output).await {
        Ok(Ok(output)) => {
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push('\n');
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            text
        }
        _ => String::new(),
    }
}

pub(crate) async fn namespaces_restricted() -> bool {
    cfg!(target_os = "linux")
        && tokio::fs::read_to_string(USERNS_RESTRICTION)
            .await
            .is_ok_and(|value| value.trim() == "1")
}

/// Whether the browser would be refused its sandbox: known before the first start, so that the
/// panel can offer the setup. A profile on the disk can still be unloaded; only a failed start
/// tells that without root.
pub async fn sandbox_blocked() -> bool {
    namespaces_restricted().await
        && !tokio::fs::try_exists(APPARMOR_PROFILE_PATH)
            .await
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libraries_are_read_from_what_the_loader_and_ldd_print() {
        let loader = "chrome-headless-shell: error while loading shared libraries: libnspr4.so: cannot open shared object file";
        assert_eq!(matches(LOADER_ERROR.as_ref(), loader), ["libnspr4.so"]);
        let ldd = "\tlinux-vdso.so.1 (0x00007ffd)\n\tlibnspr4.so => not found\n\tlibc.so.6 => /lib/libc.so.6 (0x7f)\n\tlibnss3.so => not found\n";
        assert_eq!(
            matches(MISSING_LIBRARY.as_ref(), ldd),
            ["libnspr4.so", "libnss3.so"]
        );
    }

    #[tokio::test]
    async fn a_refused_sandbox_names_the_command() {
        let problem = diagnose(
            Path::new("chrome-headless-shell"),
            "[1:1] FATAL: No usable sandbox! Update your kernel",
            "sudo vanish browser setup",
        )
        .await;
        if let Some(problem @ HostProblem::Sandbox { .. }) = &problem {
            assert!(problem.to_string().contains("`sudo vanish browser setup`"));
            assert!(problem.setup().is_some());
        } else {
            assert_eq!(problem, Some(HostProblem::Root));
        }
    }
}
