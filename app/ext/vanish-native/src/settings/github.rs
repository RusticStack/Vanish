//! Git, GitHub and each Gitea instance on a server. Only the CLIs handle sign-in.

use nsh_core::prelude::*;
use vanish_client::ServerKey;
use vanish_client::contracts::{
    Empty, SourceControlDiscoveryResult, SourceControlDiscoveryStatus as Found,
    SourceControlProviderAuthStatus as Auth, SourceControlProviderDiscoveryItem as Provider,
    VcsDriverKind, methods, pull::instance,
};

use crate::live;

/// The programs on one computer.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SourceControlState {
    /// How to install Git, when it is missing.
    pub git_missing: Option<String>,
    /// One row per instance, or one for a program with no accounts.
    pub providers: Vec<SourceControlAccount>,
}

/// What a program can do on one site.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct SourceControlAccount {
    /// The program's name.
    pub cli: String,
    /// Its version, such as "2.83.1".
    pub version: Option<String>,
    /// Gitea sites include the scheme, port and base path.
    pub host: Option<String>,
    /// Sign-in status including the active account, if known.
    pub title: String,
    /// How to resolve a problem.
    pub detail: Option<String>,
    /// The program is installed and signed in.
    pub ok: bool,
    /// A command to copy and run on the server.
    pub command: Option<String>,
}

/// "2.83.1" of "gh version 2.83.1 (2025-11-13)".
fn number(version: &str) -> String {
    let mut words = version.split_whitespace();
    let number = words.find(|word| word.starts_with(|c: char| c.is_ascii_digit()));
    number.unwrap_or(version).to_owned()
}

fn account(provider: Provider) -> Option<SourceControlAccount> {
    let auth = provider.auth;
    let installed = provider.status == Found::Available;
    let (name, host, command) = match provider.kind.as_str() {
        "github" => (
            "GitHub",
            auth.host.0,
            (installed && auth.status == Auth::Unauthenticated).then(|| "gh auth login".to_owned()),
        ),
        "gitea" => {
            // Only a validated instance root can go into a command pasted into a shell.
            let host = match auth.host.0 {
                Some(raw) => Some(instance(&raw)?),
                None => None,
            };
            let command = match &host {
                Some(host) => format!("gt auth login --host {host}"),
                None => "gt auth login".to_owned(),
            };
            ("Gitea", host, Some(command))
        }
        _ => return None,
    };
    let cli = format!("{name} CLI");
    let (title, detail) = match (installed, auth.status) {
        (false, _) => (
            format!("The {cli} is not installed"),
            Some(provider.install_hint.replace('`', "")),
        ),
        (true, Auth::Unauthenticated) => (
            format!("Not signed in to {name}"),
            Some("Run this in a terminal on the server, then check again.".to_owned()),
        ),
        (true, Auth::Unknown) => (
            format!("Could not check the {name} sign-in"),
            Some(
                auth.detail
                    .0
                    .or(provider.detail.0)
                    .unwrap_or_else(|| format!("The {cli} did not say whether it is signed in.")),
            ),
        ),
        (true, Auth::Authenticated) => (
            match auth.account.0 {
                Some(user) => format!("Signed in as {user}"),
                None => format!("Signed in to {name}"),
            },
            None,
        ),
    };
    Some(SourceControlAccount {
        cli,
        version: provider.version.0.as_deref().map(number),
        host,
        title,
        detail,
        ok: installed && auth.status == Auth::Authenticated,
        command,
    })
}

fn state(found: SourceControlDiscoveryResult) -> SourceControlState {
    SourceControlState {
        git_missing: found
            .version_control_systems
            .into_iter()
            .find(|system| system.kind == VcsDriverKind::Git)
            .filter(|git| git.status != Found::Available)
            .map(|git| git.install_hint),
        providers: found
            .source_control_providers
            .into_iter()
            .filter_map(account)
            .collect(),
    }
}

/// The server's source control programs.
#[module]
pub struct SourceControl;

#[module]
impl SourceControl {
    /// Looks for Git, gh, gt and their active accounts on demand.
    pub async fn check(server: String) -> Result<SourceControlState, String> {
        live::command(|client| {
            client.call::<methods::ServerDiscoverSourceControl>(ServerKey::new(server), &Empty {})
        })
        .await
        .map(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanish_client::contracts::{
        EffectOption, SourceControlProviderAuth, SourceControlProviderKind,
    };

    fn provider(kind: &str, host: Option<&str>, user: Option<&str>) -> Provider {
        let version = if kind == "github" {
            "gh version 2.83.1 (2025-11-13)"
        } else {
            "gt version 2.3.0"
        };
        Provider {
            kind: SourceControlProviderKind::new(kind).unwrap(),
            label: kind.to_owned(),
            executable: None,
            status: Found::Available,
            version: EffectOption(Some(version.to_owned())),
            install_hint: "Install `gt`.".to_owned(),
            detail: EffectOption(None),
            auth: SourceControlProviderAuth {
                status: if user.is_some() {
                    Auth::Authenticated
                } else {
                    Auth::Unauthenticated
                },
                account: EffectOption(user.map(str::to_owned)),
                host: EffectOption(host.map(str::to_owned)),
                detail: EffectOption(None),
                accounts: None,
            },
        }
    }

    #[test]
    fn github_and_each_gitea_keep_their_own_sign_in() {
        let rows = state(SourceControlDiscoveryResult {
            version_control_systems: Vec::new(),
            source_control_providers: vec![
                provider("github", Some("github.com"), Some("octocat")),
                provider("gitea", Some("https://code.example.org"), Some("ada")),
                provider("gitea", Some("https://code.example.org:3443/Team"), None),
            ],
        })
        .providers;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].title, "Signed in as octocat");
        assert_eq!(rows[0].version.as_deref(), Some("2.83.1"));
        assert!(rows[0].command.is_none());
        assert_eq!(rows[1].title, "Signed in as ada");
        assert_eq!(rows[1].version.as_deref(), Some("2.3.0"));
        assert_eq!(
            rows[1].command.as_deref(),
            Some("gt auth login --host https://code.example.org")
        );
        assert_eq!(rows[2].title, "Not signed in to Gitea");
        assert_eq!(
            rows[2].command.as_deref(),
            Some("gt auth login --host https://code.example.org:3443/Team")
        );
    }

    #[test]
    fn gitea_without_an_instance_distinguishes_signed_out_failed_and_missing() {
        let mut gt = provider("gitea", None, None);
        let out = account(gt.clone()).unwrap();
        assert_eq!(out.command.as_deref(), Some("gt auth login"));
        assert_eq!(out.title, "Not signed in to Gitea");
        gt.auth.status = Auth::Unknown;
        gt.detail = EffectOption(Some("Check gt auth status.".to_owned()));
        let unknown = account(gt.clone()).unwrap();
        assert_eq!(unknown.title, "Could not check the Gitea sign-in");
        assert_eq!(unknown.detail.as_deref(), Some("Check gt auth status."));
        gt.status = Found::Missing;
        gt.version = EffectOption(None);
        let missing = account(gt).unwrap();
        assert_eq!(missing.title, "The Gitea CLI is not installed");
        assert_eq!(missing.detail.as_deref(), Some("Install gt."));
    }

    #[test]
    fn untrusted_instance_text_never_reaches_a_login_command() {
        for host in [
            "https://user@forge.example.org",
            "https://forge.example.org/a;echo",
        ] {
            assert!(account(provider("gitea", Some(host), None)).is_none());
        }
    }
}
