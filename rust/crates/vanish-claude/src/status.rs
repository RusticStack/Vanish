//! What the user's `claude` says about itself when it starts: who is signed in, its commands and
//! models, and the usage of the plan. Nothing is prompted, so no model is asked. Replaces the
//! probe of `ClaudeProvider.ts`.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc::error::TrySendError;

use crate::account::Account;
use crate::host::{Claude, HostError, Link, finish_call};
use crate::session::Control;

/// How to start the `claude` that is asked.
#[derive(Debug, Clone)]
pub struct ProbeOptions {
    pub account: Account,
    /// The user's installed `claude`; see [`crate::executable::resolve`].
    pub executable: PathBuf,
    pub cwd: Option<PathBuf>,
    /// A settings file laid over the user's settings, which must turn hooks off itself.
    pub settings_file: Option<PathBuf>,
    /// Leaves out the MCP servers of the user's files. An organization's own MCP file does that
    /// already and forbids the flag for it.
    pub without_mcp: bool,
    /// Further variables for the process.
    pub env: Vec<(String, String)>,
}

/// A started `claude` that waits for questions. It ends when this is dropped.
#[derive(Debug)]
pub struct Probe {
    claude: Claude,
    link: Option<Link>,
}

impl ProbeOptions {
    fn to_sdk(&self) -> Value {
        let mut env = self.account.environment();
        env.extend(self.env.iter().cloned());
        env.extend(
            [
                // These start further programs or ask claude.ai, which a check does not need.
                ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
                ("CLAUDE_CODE_AUTO_CONNECT_IDE", "0"),
                ("CLAUDE_CODE_IDE_SKIP_AUTO_INSTALL", "1"),
            ]
            .map(|(name, value)| (name.to_owned(), value.to_owned())),
        );
        env.remove("FORCE_CODE_TERMINAL");
        let settings = match &self.settings_file {
            Some(file) => json!(file),
            // Otherwise every check would run the user's SessionStart hooks.
            None => json!({ "disableAllHooks": true }),
        };
        let mut options = json!({
            "persistSession": false,
            "pathToClaudeCodeExecutable": self.executable,
            "settingSources": ["user", "project", "local"],
            "settings": settings,
            "allowedTools": [],
            "mcpServers": {},
            "env": env,
        });
        if self.without_mcp {
            options["strictMcpConfig"] = json!(true);
        }
        if let Some(cwd) = &self.cwd {
            options["cwd"] = json!(cwd);
        }
        options
    }
}

impl Claude {
    /// Starts the user's `claude` to ask it about itself.
    ///
    /// # Errors
    ///
    /// When the worker cannot be started.
    pub async fn probe(&self, options: &ProbeOptions) -> Result<Probe, HostError> {
        let open = json!({ "op": "open", "options": options.to_sdk() });
        let link = self.attach(open).await?;
        Ok(Probe {
            claude: self.clone(),
            link: Some(link),
        })
    }
}

impl Probe {
    async fn ask(&self, control: Control) -> Result<Value, HostError> {
        let session = self.link.as_ref().map(|link| link.id);
        let (method, arguments) = control.call();
        let answer = self.claude.start_call(session, method, arguments).await?;
        finish_call(tokio::time::timeout(Claude::call_timeout(), answer).await)
    }

    /// The SDK's `initializationResult`: account, commands and models.
    ///
    /// # Errors
    ///
    /// When `claude` does not start or answers with an error.
    pub async fn initialization(&self) -> Result<Value, HostError> {
        self.ask(Control::InitializationResult).await
    }

    /// Plan limits as the program reports them; see [`Control::Usage`].
    ///
    /// # Errors
    ///
    /// When `claude` answers with an error or is too old to answer.
    pub async fn usage(&self) -> Result<Value, HostError> {
        self.ask(Control::Usage).await
    }

    /// Lets the program finish what it does in the background, such as storing a gateway's
    /// model list, before it ends.
    pub fn end_after(self, wait: Duration) {
        if wait.is_zero() {
            return;
        }
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            drop(self);
        });
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        let Some(link) = self.link.take() else { return };
        let close = json!({ "op": "close", "session": link.id }).to_string();
        if let Err(TrySendError::Full(close)) = link.tx.try_send(close)
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let tx = link.tx.clone();
            runtime.spawn(async move { tx.send(close).await });
        }
        self.claude.detach(link.id);
    }
}
