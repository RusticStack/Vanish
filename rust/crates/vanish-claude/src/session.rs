//! One conversation with Claude through the worker.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::account::Account;
use crate::event::Event;
use crate::host::{CREDIT, Claude, Frame, HostError, Inbound, Link, finish_call};
use crate::message::AttachmentBudget;
use crate::modes::auto_unavailable_message;
use crate::options::{PermissionMode, SessionOptions};
use crate::transcripts::subagent_effort;
use crate::translate::{Decision, Out, Translator};

/// Claude Code writes its transcript in batches; a subagent can end before its reply is there.
const TRANSCRIPT_FLUSH: Duration = Duration::from_millis(500);
/// How the program refuses `bypassPermissions` as root, which it explains only on stderr.
const ROOT_REFUSAL: &str =
    "--dangerously-skip-permissions cannot be used with root/sudo privileges for security reasons";

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Host(#[from] HostError),
    #[error("the Claude session has ended")]
    Closed,
    #[error("request {0} is not waiting for this answer")]
    NotPending(u64),
}

/// A request to the running CLI, one per public method of the SDK's `Query`.
#[derive(Debug, Clone)]
pub enum Control {
    SetModel(String),
    SetPermissionMode(PermissionMode),
    ApplyFlagSettings(Map<String, Value>),
    SetMcpServers(Map<String, Value>),
    McpServerStatus,
    ReconnectMcpServer(String),
    /// Starts the CLI's own sign-in to a server. Answers `response` with `authUrl` and
    /// `requiresUserAction`.
    AuthenticateMcpServer(String),
    /// The address the sign-in page sent the user's browser to.
    SubmitMcpCallback {
        server: String,
        url: String,
    },
    ReadMcpResource {
        server: String,
        uri: String,
    },
    StopTask(String),
    /// Moves running work to the background; `None` moves all of it.
    BackgroundTasks(Option<String>),
    ContextUsage,
    /// Reads the skills from disk again and lists them.
    ReloadSkills,
    /// Reads the plugins from disk again and lists them with their commands and agents.
    ReloadPlugins,
    /// Plan limits and reset times as the CLI reports them. The SDK marks this experimental.
    Usage,
    InitializationResult,
    RewindFiles {
        user_message_id: String,
        dry_run: bool,
    },
}

impl Control {
    pub(crate) fn call(self) -> (&'static str, Value) {
        match self {
            Self::SetModel(model) => ("setModel", json!([model])),
            Self::SetPermissionMode(mode) => ("setPermissionMode", json!([mode.as_str()])),
            Self::ApplyFlagSettings(settings) => ("applyFlagSettings", json!([settings])),
            Self::SetMcpServers(servers) => ("setMcpServers", json!([servers])),
            Self::McpServerStatus => ("mcpServerStatus", json!([])),
            Self::ReconnectMcpServer(name) => ("reconnectMcpServer", json!([name])),
            // The SDK has no method for these two; `request` sends them as they are.
            Self::AuthenticateMcpServer(server) => (
                "request",
                json!([{ "subtype": "mcp_authenticate", "serverName": server }]),
            ),
            Self::SubmitMcpCallback { server, url } => (
                "request",
                json!([{
                    "subtype": "mcp_oauth_callback_url",
                    "serverName": server,
                    "callbackUrl": url,
                }]),
            ),
            Self::ReadMcpResource { server, uri } => ("readMcpResource", json!([server, uri])),
            Self::StopTask(task) => ("stopTask", json!([task])),
            Self::BackgroundTasks(tool) => (
                "backgroundTasks",
                tool.map_or_else(|| json!([]), |t| json!([t])),
            ),
            Self::ContextUsage => ("getContextUsage", json!([{ "detail": "summary" }])),
            Self::ReloadSkills => ("reloadSkills", json!([])),
            Self::ReloadPlugins => ("reloadPlugins", json!([])),
            Self::Usage => (
                "usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET",
                json!([{ "skipBehaviors": true }]),
            ),
            Self::InitializationResult => ("initializationResult", json!([])),
            Self::RewindFiles {
                user_message_id,
                dry_run,
            } => (
                "rewindFiles",
                json!([user_message_id, { "dryRun": dry_run }]),
            ),
        }
    }
}

#[derive(Debug)]
pub struct Session {
    claude: Claude,
    link: Option<Link>,
    translator: Translator,
    out: Out,
    /// Credit of the frames taken from the worker that has not gone back yet.
    unacked: usize,
    /// What attachments hold of the conversation. Build messages against it, and set it when
    /// the conversation is an old one.
    pub attachments: AttachmentBudget,
    account: Account,
    cwd: Option<PathBuf>,
    settings: Map<String, Value>,
    unanswered_timeout: Duration,
    start_timeout: Duration,
    /// The program has said something.
    heard: bool,
    refused_root: bool,
    /// When a program that has said nothing yet is given up.
    start_by: Option<Instant>,
    /// Why auto mode is off, being looked up.
    auto_reason: Option<JoinHandle<String>>,
    /// The launch call of a resumed subagent, being looked up.
    launch: Option<JoinHandle<Option<String>>>,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Translator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Translator").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Out {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Out")
            .field("events", &self.events.len())
            .finish_non_exhaustive()
    }
}

impl Claude {
    /// Starts a `claude` session in the worker, starting the worker if needed.
    ///
    /// # Errors
    ///
    /// When the worker cannot be started.
    pub async fn open(&self, options: SessionOptions) -> Result<Session, SessionError> {
        let translator = Translator::new(&options);
        let link = self
            .attach(json!({
                "op": "open",
                "options": options.to_sdk(),
                "hooks": options.hooks,
                "elicitation": options.elicitation,
                "userDialog": !options.dialog_kinds.is_empty(),
                "sdkMcpServers": options.sdk_mcp_servers,
            }))
            .await?;
        Ok(Session {
            claude: self.clone(),
            link: Some(link),
            translator,
            out: Out::default(),
            unacked: 0,
            attachments: AttachmentBudget::default(),
            account: options.account,
            cwd: options.cwd,
            settings: options.settings,
            unanswered_timeout: options.unanswered_timeout,
            start_timeout: options.start_timeout,
            heard: false,
            refused_root: false,
            start_by: None,
            auto_reason: None,
            launch: None,
        })
    }
}

impl Session {
    async fn write(&self, mut frame: Value) -> Result<(), SessionError> {
        let link = self.link.as_ref().ok_or(SessionError::Closed)?;
        frame["session"] = json!(link.id);
        link.tx
            .send(frame.to_string())
            .await
            .map_err(|_| SessionError::Closed)
    }

    /// Takes one frame of this session from the worker; `None` means the worker is gone.
    fn absorb(&mut self, inbound: Option<Inbound>) {
        let frame = inbound.map(|inbound| {
            self.unacked += inbound.cost;
            inbound.frame
        });
        if matches!(
            frame,
            Some(Frame::Message { .. } | Frame::Ask { .. } | Frame::Mcp { .. })
        ) {
            self.heard = true;
            self.start_by = None;
        }
        let out = &mut self.out;
        let error = match frame {
            Some(Frame::Message { message, .. }) => return self.translator.message(message, out),
            Some(Frame::Ask {
                id, kind, payload, ..
            }) => return self.translator.ask(id, &kind, payload, out),
            Some(Frame::Cancel { id, .. }) => return self.translator.cancel(id, out),
            Some(Frame::Mcp {
                server, message, ..
            }) => return out.events.push_back(Event::Mcp { server, message }),
            Some(Frame::Stderr { data, .. }) => {
                self.refused_root |= !self.heard && data.contains(ROOT_REFUSAL);
                return tracing::debug!(target: "claude_stderr", "{}", data.trim_end());
            }
            Some(Frame::Result { .. } | Frame::Started { .. } | Frame::Exited { .. }) => return,
            Some(Frame::End { error, .. }) => error,
            None => Some("the Claude worker stopped".to_owned()),
        };
        let error = if self.refused_root {
            Some(format!(
                "Claude Code exited before it started: {ROOT_REFUSAL}"
            ))
        } else {
            error
        };
        self.translator.closed(error, out);
        if let Some(link) = self.link.take() {
            self.claude.detach(link.id);
        }
    }

    /// Whether this program names the prompt a frame answers before the turn's result, so that
    /// frames of other turns can be told apart as they arrive.
    #[must_use]
    pub fn echoes_prompts_early(&self) -> bool {
        self.translator.echoes_early()
    }

    /// Sends a user message built with [`crate::message::UserMessage`].
    ///
    /// # Errors
    ///
    /// When the session has ended.
    pub async fn send(&mut self, message: Value) -> Result<(), SessionError> {
        self.translator.prompted(&message);
        if !self.heard && self.start_by.is_none() {
            self.start_by = Some(Instant::now() + self.start_timeout);
        }
        self.write(json!({ "op": "prompt", "message": message }))
            .await
    }

    /// Ends the input: the CLI finishes its work and exits.
    ///
    /// # Errors
    ///
    /// When the session has ended.
    pub async fn end_input(&mut self) -> Result<(), SessionError> {
        self.write(json!({ "op": "end" })).await
    }

    /// Stops the running turn; it ends with an interrupted [`Event::TurnEnd`].
    ///
    /// # Errors
    ///
    /// When the session has ended or the CLI refuses.
    pub async fn interrupt(&mut self) -> Result<(), SessionError> {
        self.translator.interrupting();
        self.query("interrupt", json!([])).await.map(drop)
    }

    /// Whether the program is in plan mode, which it can also enter by itself.
    #[must_use]
    pub fn planning(&self) -> bool {
        self.translator.planning
    }

    /// Asks the running CLI for something and returns its answer as the SDK gives it.
    ///
    /// # Errors
    ///
    /// When the session has ended, the CLI refuses or it does not answer in time.
    pub async fn control(&mut self, control: Control) -> Result<Value, SessionError> {
        let usage = matches!(control, Control::Usage);
        let mode = match &control {
            Control::SetPermissionMode(mode) => Some(*mode),
            _ => None,
        };
        let (method, args) = control.call();
        let value = self.query(method, args).await?;
        if let Some(mode) = mode {
            self.translator.planning = mode == PermissionMode::Plan;
        }
        if usage {
            self.translator.learn_usage(&value);
        }
        Ok(value)
    }

    async fn query(&mut self, method: &str, args: Value) -> Result<Value, SessionError> {
        let id = self.link.as_ref().ok_or(SessionError::Closed)?.id;
        let result = self.claude.start_call(Some(id), method, args).await?;
        let outcome = tokio::time::timeout(Claude::call_timeout(), result).await;
        Ok(finish_call(outcome)?)
    }

    /// Sends what the translator answers on its own and returns credit for the frames taken.
    /// Cancel safe: each is kept until it is sent.
    async fn flush(&mut self) {
        while let Some((id, value)) = self.out.replies.front() {
            let frame = json!({ "op": "answer", "id": id, "value": value });
            // A session that has ended has nothing left to answer.
            let _ = self.write(frame).await;
            self.out.replies.pop_front();
        }
        if self.unacked >= CREDIT / 4 {
            let _ = self
                .write(json!({ "op": "credit", "bytes": self.unacked }))
                .await;
            self.unacked = 0;
        }
    }

    async fn reply(&mut self, id: u64, value: Value) -> Result<(), SessionError> {
        self.write(json!({ "op": "answer", "id": id, "value": value }))
            .await
    }

    /// Answers [`Event::Permission`].
    ///
    /// # Errors
    ///
    /// When the request is no longer waiting or the session has ended.
    pub async fn answer_permission(
        &mut self,
        id: u64,
        decision: &Decision,
    ) -> Result<(), SessionError> {
        let value = self
            .translator
            .decide(id, decision)
            .ok_or(SessionError::NotPending(id))?;
        self.reply(id, value).await
    }

    /// Answers [`Event::Question`]; `answers` maps each question to its chosen labels.
    ///
    /// # Errors
    ///
    /// When the request is no longer waiting or the session has ended.
    pub async fn answer_question(
        &mut self,
        id: u64,
        answers: &[(String, Vec<String>)],
    ) -> Result<(), SessionError> {
        let answers = answers
            .iter()
            .map(|(q, a)| (q.clone(), json!(a.join(", "))))
            .collect();
        let value = self
            .translator
            .answer_question(id, answers)
            .ok_or(SessionError::NotPending(id))?;
        self.reply(id, value).await
    }

    /// Answers [`Event::Ask`] with the value the SDK callback returns.
    ///
    /// # Errors
    ///
    /// When the request is no longer waiting or the session has ended.
    pub async fn answer(&mut self, id: u64, value: Value) -> Result<(), SessionError> {
        if !self.translator.answered(id) {
            return Err(SessionError::NotPending(id));
        }
        self.reply(id, value).await
    }

    /// Sends a JSON-RPC message of an in-process MCP server back to the CLI.
    ///
    /// # Errors
    ///
    /// When the session has ended.
    pub async fn reply_mcp(&mut self, server: &str, message: Value) -> Result<(), SessionError> {
        self.write(json!({ "op": "mcp", "server": server, "message": message }))
            .await
    }

    /// Looks up what the last frames left open. Cancel safe: each stays open until found.
    async fn follow_up(&mut self) {
        while let Some(task_id) = self.translator.launch_wanted.front().cloned() {
            let lookup = self.launch.get_or_insert_with(|| {
                let claude = self.claude.clone();
                let (account, cwd) = (self.account.clone(), self.cwd.clone());
                let session = self.translator.session_id().unwrap_or_default().to_owned();
                let task = task_id.clone();
                tokio::spawn(async move {
                    claude
                        .subagent_launch(&account, &session, &task, cwd.as_deref())
                        .await
                })
            });
            let found = lookup.await.unwrap_or(None);
            self.launch = None;
            self.translator.launch_wanted.pop_front();
            if let Some(launch) = found {
                self.translator.launched_by(&task_id, launch, &mut self.out);
            }
        }
        if self.translator.take_auto_refusal() {
            let claude = self.claude.clone();
            let (account, cwd, settings) = (
                self.account.clone(),
                self.cwd.clone(),
                self.settings.clone(),
            );
            self.auto_reason = Some(tokio::spawn(async move {
                let found = claude
                    .mode_availability(&account, cwd.as_deref(), &settings)
                    .await
                    .inspect_err(|error| tracing::debug!(%error, "could not read Claude settings"));
                auto_unavailable_message(found.ok().and_then(|found| found.auto_disabled_by))
            }));
        }
        if let Some(lookup) = &mut self.auto_reason {
            let message = lookup
                .await
                .unwrap_or_else(|_| auto_unavailable_message(None));
            self.auto_reason = None;
            self.out.events.push_back(Event::Notice {
                id: "auto-mode-unavailable".to_owned(),
                message,
            });
        }
        while let Some((task_id, ended)) = self.translator.effort_wanted.front().cloned() {
            let effort = match self.translator.session_id() {
                Some(session) => {
                    let folder = self.account.resolved_config_dir();
                    let mut effort = subagent_effort(&folder, session, &task_id).await;
                    if effort.is_none() && ended {
                        tokio::time::sleep(TRANSCRIPT_FLUSH).await;
                        effort = subagent_effort(&folder, session, &task_id).await;
                    }
                    effort
                }
                None => None,
            };
            self.translator.effort_wanted.pop_front();
            if let Some(effort) = effort {
                self.translator.set_effort(&task_id, effort, &mut self.out);
            }
        }
    }

    /// Fails the turn of a `claude` that stopped answering and ends the session, so the next
    /// one starts a fresh program.
    fn give_up(&mut self) {
        if !self
            .translator
            .stalled(self.unanswered_timeout, &mut self.out)
        {
            return;
        }
        self.close();
        self.translator.closed(None, &mut self.out);
    }

    /// Gives up a `claude` that never started: it would leave its turn starting for ever.
    fn never_started(&mut self) {
        self.start_by = None;
        self.close();
        let message = "Claude timed out while starting up. Retry the turn; if it keeps failing, check Claude and the server logs.";
        self.translator
            .closed(Some(message.to_owned()), &mut self.out);
    }

    /// Ends the session in the worker.
    fn close(&mut self) {
        let Some(link) = self.link.take() else {
            return;
        };
        let close = json!({ "op": "close", "session": link.id }).to_string();
        if let Err(tokio::sync::mpsc::error::TrySendError::Full(close)) = link.tx.try_send(close)
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let tx = link.tx.clone();
            runtime.spawn(async move { tx.send(close).await });
        }
        self.claude.detach(link.id);
    }

    /// The next event, or `None` once the session is over. Cancel safe.
    pub async fn next_event(&mut self) -> Option<Event> {
        loop {
            self.flush().await;
            self.follow_up().await;
            if let Some(event) = self.out.events.pop_front() {
                self.attachments.observe(&event);
                return Some(event);
            }
            let unanswered = self
                .translator
                .waiting_since()
                .map(|since| since + self.unanswered_timeout);
            let start_by = self.start_by;
            let deadline = unanswered.into_iter().chain(start_by).min();
            let link = self.link.as_mut()?;
            tokio::select! {
                biased;
                frame = link.rx.recv() => self.absorb(frame),
                () = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)),
                    if deadline.is_some() => {
                        if start_by.is_some_and(|at| at <= Instant::now()) {
                            self.never_started();
                        } else {
                            self.give_up();
                        }
                    }
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(lookup) = self.auto_reason.take() {
            lookup.abort();
        }
        if let Some(lookup) = self.launch.take() {
            lookup.abort();
        }
        self.close();
    }
}
