//! The WSL distributions of this computer, and `wsl.exe` in the place of `ssh`.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::error::{SshError, tail};
use crate::process;
use crate::target::SshTarget;

/// Without WSL, Windows has a `wsl.exe` that only offers to install it, so nothing starts it to
/// find out what there is.
const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss";
/// They belong to programs that keep them for themselves.
const OF_PROGRAMS: [&str; 3] = ["docker-desktop", "rancher-desktop", "podman-machine"];

fn system_program(name: &str) -> PathBuf {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    [PathBuf::from(windows), "System32".into(), name.into()]
        .iter()
        .collect()
}

/// The names of the WSL 2 distributions that are installed, the default one first. None where
/// there is no WSL.
pub async fn distributions() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let mut command = Command::new(system_program("reg.exe"));
    command
        .args(["query", KEY, "/s"])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    process::prepare(&mut command);
    match tokio::time::timeout(Duration::from_secs(10), command.output()).await {
        Ok(Ok(output)) => installed(&String::from_utf8_lossy(&output.stdout)),
        _ => Vec::new(),
    }
}

/// Reads what `reg query /s` prints: a line for each key, then its values, indented.
fn installed(printed: &str) -> Vec<String> {
    let mut default = None;
    let mut found: Vec<(&str, &str)> = Vec::new();
    for block in printed.split("HKEY_").skip(1) {
        let id = block.lines().next().unwrap_or_default().trim_end();
        let id = id.rsplit('\\').next().unwrap_or_default();
        let value = |wanted: &str| {
            block.lines().skip(1).find_map(|line| {
                let (name, rest) = line.trim().split_once("    REG_")?;
                let (_, value) = rest.split_once("    ")?;
                (name == wanted).then_some(value)
            })
        };
        if let Some(id) = value("DefaultDistribution") {
            default = Some(id);
        }
        if let Some(name) = value("DistributionName")
            && value("Version") == Some("0x2")
            // While it is installed or removed it has another one.
            && value("State") == Some("0x1")
            && !OF_PROGRAMS.iter().any(|program| name.starts_with(program))
        {
            found.push((id, name));
        }
    }
    found.sort_by_key(|(id, name)| (Some(*id) != default, name.to_lowercase()));
    found.into_iter().map(|(_, name)| name.to_owned()).collect()
}

/// `remote` as `ssh` would give it to the login shell of the default user.
pub(crate) fn command(target: &SshTarget, remote: &[String]) -> Command {
    let mut command = Command::new(system_program("wsl.exe"));
    command
        .args(["-d", target.host(), "--exec", "sh", "-c"])
        // It starts in this program's folder otherwise, which is slow to reach from there.
        .arg(format!("cd; {}", remote.join(" ")))
        .env("WSL_UTF8", "1");
    process::prepare(&mut command);
    command
}

/// Why `wsl.exe` ended with `code`. What it says itself is in the language of Windows and goes to
/// standard output, but it names an error the same everywhere.
pub(crate) fn failure(
    target: &SshTarget,
    code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> SshError {
    let name = target.host();
    let (stdout, stderr) = (stdout.replace('\0', ""), stderr.replace('\0', ""));
    let text = match (stderr.trim(), stdout.trim()) {
        ("", "") => {
            let exit = code.map_or_else(|| "unknown".to_owned(), |code| code.to_string());
            return SshError::Connection(format!("{name} ended the connection (exit {exit})."));
        }
        ("", stdout) => stdout,
        (stderr, _) => stderr,
    };
    if stdout.contains("WSL_E_DISTRO_NOT_FOUND") {
        SshError::BadConfig(format!(
            "Windows has no distribution called {name} any more."
        ))
    } else if code == Some(-1) {
        SshError::Unreachable(tail(text))
    } else {
        SshError::Remote(tail(text))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn distributions_are_read_from_the_registry() {
        let printed = r"
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss
    DefaultDistribution    REG_SZ    {2}
    DefaultVersion    REG_DWORD    0x2

HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss\{1}
    State    REG_DWORD    0x1
    DistributionName    REG_SZ    Debian
    Version    REG_DWORD    0x2
    BasePath    REG_SZ    C:\Users\ada\wsl    x

HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss\{2}
    State    REG_DWORD    0x1
    DistributionName    REG_SZ    My Ubuntu
    Version    REG_DWORD    0x2

HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss\{3}
    State    REG_DWORD    0x1
    DistributionName    REG_SZ    Old
    Version    REG_DWORD    0x1

HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss\{4}
    State    REG_DWORD    0x3
    DistributionName    REG_SZ    Arriving
    Version    REG_DWORD    0x2

HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Lxss\{5}
    State    REG_DWORD    0x1
    DistributionName    REG_SZ    docker-desktop-data
    Version    REG_DWORD    0x2
";
        let printed = printed.replace('\n', "\r\n");
        assert_eq!(installed(&printed), ["My Ubuntu", "Debian"]);
        assert!(installed("").is_empty());
    }

    #[test]
    fn a_removed_distribution_is_not_asked_again() {
        let target = SshTarget::distribution("Debian");
        let said = "N\0a\0o\0 \0W\0s\0l\0/\0Service/WSL_E_DISTRO_NOT_FOUND";
        assert!(failure(&target, Some(-1), said, "").is_permanent());
        assert!(!failure(&target, Some(-1), "Wsl/Service/E_UNEXPECTED", "").is_permanent());
        let remote = failure(&target, Some(1), "", "Vanish did not start");
        assert_eq!(remote, SshError::Remote("Vanish did not start".to_owned()));
    }
}
