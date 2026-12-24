//! Whether a server can use GitHub, through the GitHub CLI and the sign-in that program keeps.

use nsh_core::prelude::*;
use vanish_client::ServerKey;
use vanish_client::contracts::{
    Empty, SourceControlDiscoveryStatus as Found, SourceControlProviderAuthStatus as Auth, methods,
};

use crate::live;

/// What the GitHub CLI said about its sign-in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum SignedIn {
    /// It has an account.
    Yes,
    /// It has none.
    No,
    /// It did not say.
    #[default]
    Unknown,
}

/// The GitHub CLI of a server.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct GitHubState {
    /// The program is there.
    pub installed: bool,
    /// Its version, such as "2.83.1".
    pub version: Option<String>,
    /// Whether it is signed in.
    pub signed_in: SignedIn,
    /// The account's name.
    pub account: Option<String>,
    /// The site the account is on.
    pub host: Option<String>,
    /// What the program said.
    pub detail: Option<String>,
    /// How to install it.
    pub hint: Option<String>,
}

/// "2.83.1" of "gh version 2.83.1 (2025-11-13)".
fn number(version: &str) -> String {
    let mut words = version.split_whitespace();
    let number = words.find(|word| word.starts_with(|c: char| c.is_ascii_digit()));
    number.unwrap_or(version).to_owned()
}

/// The GitHub CLI of a server.
#[module]
pub struct GitHub;

#[module]
impl GitHub {
    /// Asks the server to look for the program and its sign-in.
    pub async fn check(server: String) -> Result<GitHubState, String> {
        let found = live::command(|client| {
            client.call::<methods::ServerDiscoverSourceControl>(ServerKey::new(server), &Empty {})
        })
        .await?;
        let github = found
            .source_control_providers
            .into_iter()
            .find(|provider| provider.kind.as_str() == "github");
        let Some(github) = github else {
            return Ok(GitHubState::default());
        };
        Ok(GitHubState {
            installed: github.status == Found::Available,
            version: github.version.0.as_deref().map(number),
            signed_in: match github.auth.status {
                Auth::Authenticated => SignedIn::Yes,
                Auth::Unauthenticated => SignedIn::No,
                Auth::Unknown => SignedIn::Unknown,
            },
            account: github.auth.account.0,
            host: github.auth.host.0,
            detail: github.auth.detail.0.or(github.detail.0),
            hint: Some(github.install_hint.replace('`', "")).filter(|hint| !hint.is_empty()),
        })
    }
}
