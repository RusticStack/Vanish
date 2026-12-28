//! Which source control programs and accounts this server can use.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::Command;
use vanish_contracts::{
    EffectOption, Empty, Never, SourceControlDiscoveryResult, SourceControlDiscoveryStatus,
    SourceControlProviderAuth, SourceControlProviderAuthStatus, SourceControlProviderDiscoveryItem,
    SourceControlProviderKind, VcsDiscoveryItem, VcsDriverKind,
};

use crate::server::Server;

const GIT_HINT: &str =
    "Install Git from https://git-scm.com/downloads or with your package manager.";
const GH_HINT: &str = "Install the GitHub command-line tool (`gh`) from https://cli.github.com/ or \
                       with your package manager.";
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);

struct Output {
    success: bool,
    text: String,
}

/// `None` when the program is not there or does not answer.
async fn output(program: &Path, arguments: &[&str]) -> Option<Output> {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .env("GH_DEBUG", "")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    let output = tokio::time::timeout(ANSWERS_WITHIN, command.output())
        .await
        .ok()?
        .ok()?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Some(Output {
        success: output.status.success(),
        text,
    })
}

fn first_line(text: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|line| !line.is_empty()).map(str::to_owned)
}

/// The host and the account in `gh auth status`: "Logged in to github.com account name (…)".
fn signed_in(text: &str) -> Option<(String, String)> {
    let account = |section: &str| {
        let mut words = section.lines().next()?.split_whitespace();
        let host = words.next()?;
        // "as" before gh 2.40.
        matches!(words.next()?, "account" | "as").then_some(())?;
        Some((host.to_owned(), words.next()?.to_owned()))
    };
    let mut legacy = None;
    for section in text.split("Logged in to ").skip(1) {
        if section.contains("Active account: true") {
            return account(section);
        }
        if !section.contains("Active account:") && legacy.is_none() {
            legacy = account(section);
        }
    }
    legacy
}

fn gitea(found: vanish_github::GiteaDiscovery) -> Vec<SourceControlProviderDiscoveryItem> {
    let Ok(kind) = SourceControlProviderKind::new("gitea") else {
        return Vec::new();
    };
    let mut entries: Vec<_> = found
        .accounts
        .into_iter()
        .map(|account| (Some(account.host), account.user))
        .collect();
    if entries.is_empty() {
        entries.push((None, None));
    }
    entries
        .into_iter()
        .map(|(host, account)| {
            let installed = found.version.is_some();
            let status = match (installed, found.failed, account.is_some()) {
                (false, _, _) | (_, true, _) => SourceControlProviderAuthStatus::Unknown,
                (_, _, true) => SourceControlProviderAuthStatus::Authenticated,
                _ => SourceControlProviderAuthStatus::Unauthenticated,
            };
            SourceControlProviderDiscoveryItem {
                kind: kind.clone(),
                label: "Gitea".to_owned(),
                executable: Some("gt".to_owned()),
                status: if installed {
                    SourceControlDiscoveryStatus::Available
                } else {
                    SourceControlDiscoveryStatus::Missing
                },
                version: EffectOption(found.version.clone()),
                install_hint:
                    "Install the Gitea CLI (gt 2.3 or later) from https://docs.gitea.com/cli/."
                        .to_owned(),
                detail: EffectOption(
                    found
                        .failed
                        .then(|| "Check gt auth status on this computer.".to_owned()),
                ),
                auth: SourceControlProviderAuth {
                    status,
                    account: EffectOption(account),
                    host: EffectOption(host),
                    detail: EffectOption(None),
                    accounts: None,
                },
            }
        })
        .collect()
}

pub(super) async fn discover(
    server: Arc<Server>,
    _: Empty,
) -> Result<SourceControlDiscoveryResult, Never> {
    let github = async {
        let gh = match &server.whose {
            crate::replay::Accounts::Fakes(folder) => folder.join("gh"),
            crate::replay::Accounts::Real => "gh".into(),
            crate::replay::Accounts::Replay => return (None, None),
        };
        tokio::join!(
            output(&gh, &["--version"]),
            output(&gh, &["auth", "status"])
        )
    };
    let (git, (gh, auth), gt) = tokio::join!(
        output(Path::new("git"), &["--version"]),
        github,
        server.source.control.gitea_discovery()
    );
    let status = |found: &Option<Output>| match found {
        Some(found) if found.success => SourceControlDiscoveryStatus::Available,
        _ => SourceControlDiscoveryStatus::Missing,
    };
    let version = |found: &Option<Output>| {
        EffectOption(found.as_ref().and_then(|found| first_line(&found.text)))
    };
    let account = auth.as_ref().and_then(|auth| signed_in(&auth.text));
    let (host, account) = account.unzip();
    let github = SourceControlProviderKind::new("github").into_iter();
    Ok(SourceControlDiscoveryResult {
        version_control_systems: vec![VcsDiscoveryItem {
            kind: VcsDriverKind::Git,
            implemented: true,
            label: "Git".to_owned(),
            executable: Some("git".to_owned()),
            status: status(&git),
            version: version(&git),
            install_hint: GIT_HINT.to_owned(),
            detail: EffectOption(None),
        }],
        source_control_providers: github
            .map(|kind| SourceControlProviderDiscoveryItem {
                kind,
                label: "GitHub".to_owned(),
                executable: Some("gh".to_owned()),
                status: status(&gh),
                version: version(&gh),
                install_hint: GH_HINT.to_owned(),
                detail: EffectOption(None),
                auth: SourceControlProviderAuth {
                    status: match (&account, &auth) {
                        (Some(_), _) => SourceControlProviderAuthStatus::Authenticated,
                        (None, Some(_)) => SourceControlProviderAuthStatus::Unauthenticated,
                        (None, None) => SourceControlProviderAuthStatus::Unknown,
                    },
                    account: EffectOption(account.clone()),
                    host: EffectOption(host.clone()),
                    detail: EffectOption(None),
                    accounts: None,
                },
            })
            .chain(gitea(gt))
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_is_read_from_both_forms() {
        let new = "github.com\n  ✓ Logged in to github.com account someone (keyring)\n";
        let old = "github.com\n  ✓ Logged in to github.com as someone (oauth_token)\n";
        let expected = Some(("github.com".to_owned(), "someone".to_owned()));
        assert_eq!(signed_in(new), expected);
        let several = format!(
            "Logged in to github.com account other (keyring)\n  - Active account: false\n{new}  - Active account: true"
        );
        assert_eq!(signed_in(&several), expected);
        assert!(
            signed_in("Logged in to github.com account other\n - Active account: false").is_none()
        );
        assert_eq!(signed_in(old), expected);
        assert_eq!(signed_in("You are not logged into any GitHub hosts."), None);
    }
}
