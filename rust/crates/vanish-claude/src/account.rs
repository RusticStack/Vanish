//! Accounts. One account is one folder that belongs to the `claude` program, selected with
//! `CLAUDE_CONFIG_DIR` when the program starts; this crate never reads the login files in it.
//! Replaces `ClaudeHome.ts`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// How our app names itself in the CLI's user agent; the SDK documents this variable.
const CLIENT_APP: &str = concat!("vanish/", env!("CARGO_PKG_VERSION"));

/// A Claude Code session that launched us exports these. A `claude` started with them would act
/// as part of that session, or report that session's client as ours.
const HOST_SESSION_VARIABLES: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_HOST_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_DESKTOP_APP_VERSION",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CLAUDE_AGENT_SDK_VERSION",
    // Electron-hosted parents set this; a child Electron app would then run as Node and exit.
    "ELECTRON_RUN_AS_NODE",
];

/// An API key the user gave us. Never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    #[must_use]
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(..)")
    }
}

#[derive(Debug, Clone, Default)]
pub struct Account {
    /// The account's folder. `None` leaves the choice to the environment: `CLAUDE_CONFIG_DIR`
    /// if set, else `~/.claude`.
    pub config_dir: Option<PathBuf>,
    /// Used instead of the folder's sign-in when set.
    pub api_key: Option<ApiKey>,
    /// Environment of the `claude` process; `None` inherits this process's.
    pub base_env: Option<BTreeMap<String, String>>,
}

fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Expands a leading `~` in a folder the user configured.
#[must_use]
pub fn expand_home(path: &str) -> PathBuf {
    let rest = match path.strip_prefix('~') {
        Some("") => Some(""),
        Some(rest) => rest.strip_prefix(['/', '\\']),
        None => None,
    };
    match (rest, home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

impl Account {
    /// The user's home as the `claude` program of this account sees it. Without the variable the
    /// program asks the system, which names the home of this process.
    pub(crate) fn home(&self) -> PathBuf {
        let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        self.inherited()
            .remove(name)
            .filter(|home| !home.trim().is_empty())
            .map(PathBuf::from)
            .or_else(home_dir)
            .unwrap_or_default()
    }

    /// The account kept in the folder the user typed; blank means the default account.
    #[must_use]
    pub fn in_folder(folder: &str) -> Self {
        let folder = folder.trim();
        let config_dir = (!folder.is_empty()).then(|| {
            let path = expand_home(folder);
            std::path::absolute(&path).unwrap_or(path)
        });
        Self {
            config_dir,
            ..Self::default()
        }
    }

    fn inherited(&self) -> BTreeMap<String, String> {
        self.base_env.clone().unwrap_or_else(|| {
            std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                .collect()
        })
    }

    /// The environment of every `claude` process run for this account.
    #[must_use]
    pub fn environment(&self) -> BTreeMap<String, String> {
        let mut env = self.inherited();
        // Windows variable names ignore case.
        env.retain(|name, _| {
            !HOST_SESSION_VARIABLES.iter().any(|hidden| {
                if cfg!(windows) {
                    name.eq_ignore_ascii_case(hidden)
                } else {
                    name == hidden
                }
            })
        });
        if let Some(dir) = &self.config_dir {
            env.insert(
                "CLAUDE_CONFIG_DIR".to_owned(),
                dir.to_string_lossy().into_owned(),
            );
        }
        if let Some(ApiKey(key)) = &self.api_key {
            env.insert("ANTHROPIC_API_KEY".to_owned(), key.clone());
        }
        env.insert(
            "CLAUDE_AGENT_SDK_CLIENT_APP".to_owned(),
            CLIENT_APP.to_owned(),
        );
        env
    }

    /// The folder the `claude` program will use for this account.
    #[must_use]
    pub fn resolved_config_dir(&self) -> PathBuf {
        if let Some(dir) = &self.config_dir {
            return dir.clone();
        }
        // An inherited value is not shell-expanded, so a literal `~` stays literal.
        let inherited = self
            .inherited()
            .remove("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.trim().is_empty());
        let path = match inherited {
            Some(dir) => PathBuf::from(dir.trim()),
            None => self.home().join(".claude"),
        };
        std::path::absolute(&path).unwrap_or(path)
    }

    /// Accounts with equal keys reach the same folder, so their sessions can resume each other's.
    #[must_use]
    pub fn continuation_key(&self) -> String {
        let dir = self.resolved_config_dir();
        let real = std::fs::canonicalize(&dir).unwrap_or(dir);
        format!("claude:home:{}", real.display())
    }

    /// The message for a turn the API refused to authenticate.
    #[must_use]
    pub fn signed_out_message(&self, cwd: &Path) -> String {
        let quoted = |p: &Path| serde_json::Value::from(p.display().to_string()).to_string();
        let configuration =
            if self.config_dir.is_some() || self.inherited().contains_key("CLAUDE_CONFIG_DIR") {
                format!(
                    " from {}, with CLAUDE_CONFIG_DIR set to {}",
                    quoted(cwd),
                    quoted(&self.resolved_config_dir())
                )
            } else {
                String::new()
            };
        format!(
            "Claude could not authenticate. Sign in to Claude Code in this provider's settings, or run `claude auth login` on this environment's machine{configuration}, then start a new thread. For API-key authentication, check this instance's configured credentials."
        )
    }
}
