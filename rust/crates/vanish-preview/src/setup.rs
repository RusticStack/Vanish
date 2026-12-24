//! `vanish browser setup`: allows the browser's sandbox on a Linux computer and installs the
//! libraries and fonts it needs. Changes nothing without root; it then prints the command.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use crate::host::{
    APPARMOR_PROFILE, APPARMOR_PROFILE_PATH, DEBIAN_PACKAGES, HostProblem, is_root,
    missing_libraries, namespaces_restricted, printed, sandbox_blocked,
};

const FONT_PACKAGES: [&str; 2] = ["fontconfig", "fonts-liberation"];

#[derive(Debug, thiserror::Error)]
#[error("Could not {step}: {detail}")]
pub struct SetupError {
    step: String,
    detail: String,
}

async fn step(step: &str, program: &str, arguments: &[&str]) -> Result<(), SetupError> {
    let failed = |detail: String| SetupError {
        step: step.to_owned(),
        detail,
    };
    let ended = Command::new(program).args(arguments).status().await;
    match ended {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(failed(format!("{program} ended with {status}"))),
        Err(error) => Err(failed(error.to_string())),
    }
}

/// The folder of the user behind sudo, whose server it is.
pub async fn base_dir_behind_sudo() -> Option<PathBuf> {
    let user = std::env::var("SUDO_USER").ok()?;
    let entry = printed(Path::new("getent"), &["passwd", &user]).await;
    let home = entry.trim().split(':').nth(5)?;
    (!home.is_empty()).then(|| Path::new(home).join(".vanish"))
}

/// Which of the packages apt can install. One call: each loads the whole package cache.
async fn offered(names: &[&str]) -> HashSet<String> {
    let output = Command::new("apt-cache")
        .arg("policy")
        .args(names)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await;
    output.map_or_else(
        |_| HashSet::new(),
        |output| candidates(&String::from_utf8_lossy(&output.stdout)),
    )
}

fn candidates(policy: &str) -> HashSet<String> {
    let mut offered = HashSet::new();
    let mut current = "";
    for line in policy.lines() {
        if !line.starts_with(char::is_whitespace) {
            // `libnss3:` or `libnss3:amd64:`
            current = line.split(':').next().unwrap_or_default();
        } else if let Some(version) = line.trim().strip_prefix("Candidate:")
            && version.trim() != "(none)"
            && !current.is_empty()
        {
            offered.insert(current.to_owned());
        }
    }
    offered
}

/// Any browser that was installed below the folder.
fn installed(base: &Path) -> Option<PathBuf> {
    let folders = |path: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(path)
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    };
    folders(&base.join("tools").join("chrome-headless-shell"))
        .iter()
        .flat_map(|platform| folders(platform))
        .map(|version| version.join("chrome-headless-shell"))
        .find(|program| program.is_file())
}

/// Chrome starts without fonts, but pages then show no text. Without fontconfig there is no
/// `fc-match` at all, which counts as no font.
async fn has_font() -> bool {
    let font = printed(Path::new("fc-match"), &["--format=%{file}", "sans-serif"]).await;
    !font.trim().is_empty()
}

/// Sets this computer up for the browser of the server whose data is in `base`; `command` is this
/// very command with sudo. Tells its progress through `say`.
///
/// # Errors
/// When a step failed; the ones before it stay done.
pub async fn setup(base: &Path, command: &str, say: impl Fn(&str)) -> Result<(), SetupError> {
    if !cfg!(target_os = "linux") {
        say("Nothing to set up: Vanish's browser runs as is on this system.");
        return Ok(());
    }
    let root = is_root().await;
    // Root, unless sudo came from another user, is likely the server's own account.
    let own_account = root && std::env::var("SUDO_USER").is_ok_and(|user| user != "root");
    let warning = (root && !own_account).then(|| HostProblem::Root.to_string());
    let restricted = namespaces_restricted().await;
    // The kernel can lack a profile that is on the disk, and only root can read the loaded ones,
    // so root loads it again on every run.
    let profile = if root {
        restricted
    } else {
        sandbox_blocked().await
    };
    let browser = installed(base);
    let missing = match &browser {
        Some(browser) => missing_libraries(browser).await,
        None => Vec::new(),
    };
    let fonts = !has_font().await;

    if !profile && missing.is_empty() && !fonts {
        let ready = if browser.is_some() {
            "This computer is ready for Vanish's browser."
        } else {
            "Chrome's sandbox is allowed here. Vanish's browser installs on first use; if it then reports missing libraries, run this again."
        };
        say(warning.as_deref().unwrap_or(ready));
        if restricted && !root {
            say(&format!(
                "If the browser still reports a blocked sandbox, the AppArmor profile at {APPARMOR_PROFILE_PATH} is not loaded. To load it, run:\n\n  {command}\n"
            ));
        }
        return Ok(());
    }
    if !root {
        if profile {
            say(&format!(
                "This computer blocks the sandbox Vanish's browser runs in. Setup installs an AppArmor profile at {APPARMOR_PROFILE_PATH} that allows it."
            ));
        }
        if !missing.is_empty() {
            say(&format!(
                "Vanish's browser is missing {}; setup installs them.",
                missing.join(", ")
            ));
        }
        if fonts {
            say("Vanish's browser needs fontconfig and system fonts; setup installs them.");
        }
        say(&format!("\nThis needs root. Run:\n\n  {command}\n"));
        return Ok(());
    }

    if profile {
        // An existing profile may carry an administrator's edits, so it is loaded as it is.
        let known = Path::new(APPARMOR_PROFILE_PATH).exists();
        if !known {
            std::fs::write(APPARMOR_PROFILE_PATH, APPARMOR_PROFILE).map_err(|error| {
                SetupError {
                    step: format!("write {APPARMOR_PROFILE_PATH}"),
                    detail: error.to_string(),
                }
            })?;
        }
        step(
            "load the AppArmor profile",
            "apparmor_parser",
            &["-r", APPARMOR_PROFILE_PATH],
        )
        .await?;
        say(&format!(
            "Loaded the AppArmor profile at {APPARMOR_PROFILE_PATH} that allows Chrome's sandbox for Vanish's browser."
        ));
    }
    if missing.is_empty() && !fonts {
        say(warning
            .as_deref()
            .unwrap_or("This computer is ready for Vanish's browser."));
        return Ok(());
    }
    if !Path::new("/usr/bin/apt-get").exists() {
        if !missing.is_empty() {
            say(&format!(
                "Vanish's browser is missing {}. Install them with your package manager, then run this again.",
                missing.join(", ")
            ));
        }
        if fonts {
            say(
                "Vanish's browser needs fontconfig and system fonts. Install them with your package manager, then run this again.",
            );
        }
        return Ok(());
    }
    step("refresh the package lists", "apt-get", &["update"]).await?;
    let install = ["install", "-y", "--no-install-recommends"];
    if !missing.is_empty() {
        let unsure: Vec<&str> = DEBIAN_PACKAGES
            .iter()
            .filter(|names| names.len() > 1)
            .flat_map(|names| names.iter().copied())
            .collect();
        let offered = offered(&unsure).await;
        let packages = DEBIAN_PACKAGES.iter().filter_map(|names| {
            let known = names.iter().find(|name| offered.contains(**name));
            known.or_else(|| names.first()).copied()
        });
        let arguments: Vec<&str> = install.into_iter().chain(packages).collect();
        step("install the browser's libraries", "apt-get", &arguments).await?;
        say("Installed the browser's libraries.");
    }
    if fonts {
        let arguments: Vec<&str> = install.into_iter().chain(FONT_PACKAGES).collect();
        step("install the browser's fonts", "apt-get", &arguments).await?;
        if !has_font().await {
            say(
                "Font packages are installed, but Fontconfig still finds no system font. Check its configuration and run setup again.",
            );
            return Ok(());
        }
        say(
            "Installed the browser's fonts. Restart the Vanish server if browser tabs were already open.",
        );
    }
    say(warning
        .as_deref()
        .unwrap_or("This computer is ready for Vanish's browser."));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::candidates;

    #[test]
    fn packages_with_a_candidate_can_be_installed() {
        let policy = "libasound2t64:\n  Installed: (none)\n  Candidate: 1.2.11-1\n  Version table:\n     1.2.11-1 500\nlibasound2:\n  Installed: (none)\n  Candidate: (none)\nlibnss3:amd64:\n  Candidate: 2:3.98\n";
        let offered = candidates(policy);
        assert!(offered.contains("libasound2t64") && offered.contains("libnss3"));
        assert_eq!(offered.len(), 2);
    }
}
