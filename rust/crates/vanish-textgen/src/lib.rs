//! Short texts a model writes in one go: chat titles, commit messages and branch names.
//!
//! Each request runs the vendor's own program once (`claude -p`, `codex exec`, `agy acp`) with
//! the user's account, without tools and without touching the project. The prompts, limits and
//! timeouts are those of the TypeScript server, since every run costs the user's allowance. A
//! failure is an [`Error`]; the caller falls back to its plain text.

mod accounts;
mod antigravity;
mod choose;
mod claude;
mod codex;
mod links;
#[cfg(test)]
mod parity;
mod prompt;
mod reply;
mod run;
mod style;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    BranchNamingMode, ChatAttachment, ModelSelection, ProjectId, ServerProvider, ServerSettings,
    SourceControlWritingStyleMode,
};
use vanish_git::Git;
use vanish_git::branch_name::{
    Naming, branch_name_from_title, feature_branch_name, generated_branch_name,
};
use vanish_git::text::js_trim;
use vanish_github::GitHub;

pub use accounts::ServerAccounts;
pub use antigravity::Antigravity;
use choose::Chooser;
pub use claude::Claude;
pub use prompt::{ForkSource, TitleSubject};

/// A chat's first message waits for its branch name.
const BRANCH_NAME_TIMEOUT: Duration = Duration::from_secs(20);

const COMMIT_SCHEMA: &str = r#"{"type":"object","properties":{"subject":{"type":"string"},"body":{"type":"string"}},"required":["subject","body"],"additionalProperties":false}"#;
const COMMIT_AND_BRANCH_SCHEMA: &str = r#"{"type":"object","properties":{"subject":{"type":"string"},"body":{"type":"string"},"branch":{"type":"string"}},"required":["subject","body","branch"],"additionalProperties":false}"#;
const BRANCH_SCHEMA: &str = r#"{"type":"object","properties":{"branch":{"type":"string"}},"required":["branch"],"additionalProperties":false}"#;
const TITLE_SCHEMA: &str = r#"{"type":"object","properties":{"title":{"type":"string"},"needsRefinement":{"type":"boolean"}},"required":["title","needsRefinement"],"additionalProperties":false}"#;

/// What is being written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    CommitMessage,
    BranchName,
    ThreadTitle,
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::CommitMessage => "generateCommitMessage",
            Self::BranchName => "generateBranchName",
            Self::ThreadTitle => "generateThreadTitle",
        }
    }

    fn error(self, detail: impl Into<String>) -> Error {
        Error {
            operation: self,
            detail: detail.into(),
        }
    }

    fn invalid_answer(self, label: &str) -> Error {
        self.error(format!("{label} returned invalid structured output."))
    }
}

/// Why there is no text. `detail` is for the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Text generation failed in {}: {detail}", operation.name())]
pub struct Error {
    pub operation: Operation,
    pub detail: String,
}

/// A file sent with a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub mime_type: String,
    pub size_bytes: u64,
    /// Where an image is, for the model to look at; other files are only named.
    pub image: Option<PathBuf>,
}

impl Attachment {
    /// `path` is where the server keeps the attachment.
    #[must_use]
    pub fn new(attachment: &ChatAttachment, path: Option<PathBuf>) -> Self {
        let (name, mime_type, size_bytes, image) = match attachment {
            ChatAttachment::Image(a) => (&a.name, &a.mime_type, a.size_bytes, path),
            ChatAttachment::File(a) => (&a.name, &a.mime_type, a.size_bytes, None),
            ChatAttachment::Unknown(a) => (&a.name, &a.mime_type, a.size_bytes, None),
        };
        Self {
            name: name.clone(),
            mime_type: mime_type.clone(),
            size_bytes,
            image,
        }
    }
}

/// The program of an account, ready to run.
#[derive(Debug, Clone)]
pub enum Program {
    Claude(Claude),
    Codex(vanish_codex::Launch),
    Antigravity(Antigravity),
}

/// An account's program that nothing updates or signs in while this is held.
pub struct Opened {
    pub program: Program,
    pub hold: Box<dyn Send>,
}

/// The user's accounts and settings.
pub trait Accounts: Send + Sync {
    fn snapshots(&self) -> Arc<[ServerProvider]>;

    /// The settings, or why they cannot be read.
    fn settings(&self) -> Result<Arc<ServerSettings>, String>;

    /// The program that answers with `selection`, to run in `cwd`. Paths in the account's own
    /// settings start at `project`. The error is for the user.
    fn open(
        &self,
        selection: &ModelSelection,
        cwd: &Path,
        project: &Path,
    ) -> impl Future<Output = Result<Opened, String>> + Send;
}

/// Where a request comes from, which decides its settings and its accounts.
#[derive(Debug, Clone, Copy)]
pub struct Origin<'a> {
    pub cwd: &'a Path,
    pub project: Option<&'a ProjectId>,
    /// The model of the chat. Its account stands in when the one chosen for short texts is off
    /// or signed out; without a chat it is the project's default model.
    pub chat: Option<&'a ModelSelection>,
}

/// What a commit message is written from.
#[derive(Debug, Clone, Copy)]
pub struct Changes<'a> {
    /// `None` on a detached HEAD.
    pub branch: Option<&'a str>,
    pub staged_summary: &'a str,
    pub staged_patch: &'a str,
    /// Whether the change also needs a name for a new branch.
    pub with_branch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitMessage {
    pub subject: String,
    pub body: String,
    pub branch: Option<String>,
    /// The user asked for Conventional Commits.
    pub conventional_commits: bool,
}

/// What a chat's branch is named after.
#[derive(Debug, Clone, Copy)]
pub struct BranchSubject<'a> {
    pub message: &'a str,
    pub attachments: &'a [Attachment],
    /// The chat's title, when somebody chose it: the user renamed the chat, or an agent named
    /// the work it delegates.
    pub chosen_title: Option<&'a str>,
}

/// One question to a model.
struct Request {
    operation: Operation,
    cwd: PathBuf,
    prompt: String,
    /// The JSON schema of the answer.
    schema: &'static str,
    attachments: Vec<Attachment>,
    /// How long the model may take.
    limit: Option<Duration>,
}

async fn in_time<T>(
    operation: Operation,
    limit: Option<Duration>,
    work: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let Some(limit) = limit else {
        return work.await;
    };
    tokio::time::timeout(limit, work).await.unwrap_or_else(|_| {
        Err(operation.error(format!("Timed out after {} seconds.", limit.as_secs())))
    })
}

/// The settings and accounts a request is answered with.
struct Scene {
    settings: Arc<ServerSettings>,
    accounts: Arc<[ServerProvider]>,
}

impl Scene {
    fn chooser<'a>(&'a self, origin: Origin<'a>) -> Chooser<'a> {
        Chooser {
            accounts: &self.accounts,
            settings: &self.settings,
            project: origin.project,
            now: Timestamp::now(),
        }
    }
}

/// Writes short texts with the user's accounts.
pub struct TextGenerator<A> {
    accounts: A,
    git: Git,
    github: GitHub,
    title_folder: PathBuf,
    text_only: Arc<claude::TextOnly>,
}

impl<A: Accounts> TextGenerator<A> {
    /// `title_folder` is a folder of our own that stays empty. Claude Code keeps an entry for
    /// every folder it runs in, so all titles share this one.
    pub fn new(accounts: A, git: Git, github: GitHub, title_folder: PathBuf) -> Self {
        Self {
            accounts,
            git,
            github,
            title_folder,
            text_only: Arc::default(),
        }
    }

    /// A title for a chat, or `New thread` when the model finds none.
    ///
    /// # Errors
    ///
    /// When no account can answer, or the one asked fails.
    pub async fn thread_title(
        &self,
        origin: Origin<'_>,
        subject: &TitleSubject<'_>,
    ) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct Answer {
            title: String,
        }

        let operation = Operation::ThreadTitle;
        let scene = self.scene(operation)?;
        let chooser = scene.chooser(origin);
        let selection = choose(&chooser, operation, chooser.text_model(), origin)?;
        let linked = links::context(&self.github, subject.message).await;
        let prompt = prompt::title(subject, linked.as_deref(), chooser.title_instructions());
        let cwd = if chooser.is_claude(&selection.instance_id) {
            tokio::fs::create_dir_all(&self.title_folder)
                .await
                .map_err(|_| operation.error("Failed to create title directory"))?;
            &self.title_folder
        } else {
            origin.cwd
        };
        let request = Request {
            operation,
            cwd: cwd.to_owned(),
            prompt,
            schema: TITLE_SCHEMA,
            attachments: subject.attachments.to_vec(),
            limit: None,
        };
        let answer: Answer = self.ask(&scene, selection, origin, request).await?;
        let title = reply::thread_title(&answer.title);
        // Some models repeat the schema's key.
        if title.eq_ignore_ascii_case("title") {
            return Err(operation.error("The model returned the placeholder title \"title\"."));
        }
        Ok(title)
    }

    /// A message for staged changes, in the user's style.
    ///
    /// # Errors
    ///
    /// When no account can answer, or the one asked fails.
    pub async fn commit_message(
        &self,
        origin: Origin<'_>,
        changes: &Changes<'_>,
    ) -> Result<CommitMessage, Error> {
        #[derive(Deserialize)]
        struct Answer {
            subject: String,
            body: String,
            branch: Option<String>,
        }

        let operation = Operation::CommitMessage;
        let scene = self.scene(operation)?;
        let chooser = scene.chooser(origin);
        let writer = chooser.writer_model();
        let for_claude = chooser.is_claude(&writer.instance_id);
        let selection = choose(&chooser, operation, writer, origin)?;
        let style = chooser.writing_style();
        let request = Request {
            operation,
            cwd: origin.cwd.to_owned(),
            prompt: prompt::commit(
                changes,
                &style::instructions(style, &self.git, origin.cwd, for_claude).await,
            ),
            schema: if changes.with_branch {
                COMMIT_AND_BRANCH_SCHEMA
            } else {
                COMMIT_SCHEMA
            },
            attachments: Vec::new(),
            limit: None,
        };
        let answer: Answer = self.ask(&scene, selection, origin, request).await?;
        Ok(CommitMessage {
            subject: reply::commit_subject(&answer.subject),
            body: js_trim(&answer.body).to_owned(),
            branch: answer
                .branch
                .filter(|_| changes.with_branch)
                .map(|branch| feature_branch_name(&branch)),
            conventional_commits: style.mode == SourceControlWritingStyleMode::ConventionalCommits,
        })
    }

    /// A name for the branch of a new chat. A chosen title gives it without a model where the
    /// user has no naming rules, since the chat waits for this name.
    ///
    /// # Errors
    ///
    /// When no account can answer, the one asked fails, or it takes longer than 20 seconds.
    pub async fn branch_name(
        &self,
        origin: Origin<'_>,
        subject: &BranchSubject<'_>,
    ) -> Result<String, Error> {
        #[derive(Deserialize)]
        struct Answer {
            branch: String,
        }

        let operation = Operation::BranchName;
        let scene = self.scene(operation)?;
        let chooser = scene.chooser(origin);
        let (mode, prefix, rules) = chooser.branch_naming();
        let naming = match mode {
            BranchNamingMode::Static => Naming::Static { prefix },
            BranchNamingMode::Semantic => Naming::Semantic,
            BranchNamingMode::Custom => Naming::Custom,
        };
        if mode == BranchNamingMode::Static
            && let Some(title) = subject.chosen_title
            // A title that repeats the start of the prompt was not chosen.
            && !subject
                .message
                .trim_start()
                .starts_with(title.strip_suffix("...").unwrap_or(title))
            && let Some(name) = branch_name_from_title(title)
        {
            return Ok(generated_branch_name(&name, naming));
        }
        let selection = choose(&chooser, operation, chooser.writer_model(), origin)?;
        let request = Request {
            operation,
            cwd: origin.cwd.to_owned(),
            prompt: prompt::branch(subject.message, subject.attachments, mode, rules),
            schema: BRANCH_SCHEMA,
            attachments: subject.attachments.to_vec(),
            limit: Some(BRANCH_NAME_TIMEOUT),
        };
        let answer: Answer = self.ask(&scene, selection, origin, request).await?;
        Ok(generated_branch_name(&answer.branch, naming))
    }

    fn scene(&self, operation: Operation) -> Result<Scene, Error> {
        Ok(Scene {
            settings: self
                .accounts
                .settings()
                .map_err(|detail| operation.error(detail))?,
            accounts: self.accounts.snapshots(),
        })
    }

    /// Runs the account's program once and reads its answer. Dropping the future ends the run.
    async fn ask<T: DeserializeOwned>(
        &self,
        scene: &Scene,
        selection: ModelSelection,
        origin: Origin<'_>,
        request: Request,
    ) -> Result<T, Error> {
        let operation = request.operation;
        let account = scene
            .chooser(origin)
            .account(&selection.instance_id)
            .cloned();
        let Opened { program, hold } = self
            .accounts
            .open(&selection, &request.cwd, origin.cwd)
            .await
            .map_err(|detail| operation.error(detail))?;
        let (label, limit) = match &program {
            Program::Claude(_) => ("Claude", request.limit),
            Program::Codex(_) => ("Codex", request.limit),
            // It times the answer alone.
            Program::Antigravity(_) => ("Antigravity", None),
        };
        let text_only = Arc::clone(&self.text_only);
        let stop = CancellationToken::new();
        let _stops_with_us = stop.clone().drop_guard();
        // A task of its own, so that the program is held and cleaned up after even when the
        // caller has gone.
        let run = tokio::spawn(async move {
            let answer = match &program {
                Program::Claude(claude) => claude::run(claude, &request, &text_only, &stop).await,
                Program::Codex(launch) => {
                    codex::run(launch, account.as_ref(), &selection, &request, &stop).await
                }
                Program::Antigravity(antigravity) => {
                    antigravity::run(antigravity, &selection, &request, &stop).await
                }
            };
            drop(hold);
            answer
        });
        let answer = in_time(operation, limit, async {
            run.await
                .unwrap_or_else(|_| Err(operation.error("Text generation stopped unexpectedly.")))
        })
        .await?;
        T::deserialize(answer).map_err(|_| operation.invalid_answer(label))
    }
}

fn choose(
    chooser: &Chooser<'_>,
    operation: Operation,
    wanted: ModelSelection,
    origin: Origin<'_>,
) -> Result<ModelSelection, Error> {
    chooser.choose(wanted, origin.chat).ok_or_else(|| {
        operation.error("No text generation provider is available. Enable a provider that can generate text in Settings → Providers.")
    })
}
