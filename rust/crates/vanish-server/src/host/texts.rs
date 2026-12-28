//! Titles, commit messages and branch names from the user's models.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use vanish_contracts::{ChatAttachment, ModelSelection, ProjectId};
use vanish_core::dispatch::launch::BranchNameRequest;
use vanish_core::effects::TitleRequest;
use vanish_core::sessions::attachments::attachment_path;
use vanish_git::Git;
use vanish_git::stacked::{CommitMessageRequest, GeneratedCommitMessage, StackedError};
use vanish_github::Providers as SourceProviders;
use vanish_providers::registry::Providers;
use vanish_settings::paths::DataPaths;
use vanish_settings::settings::Settings;
use vanish_textgen::{
    Attachment, BranchSubject, Changes, ForkSource, Origin, ServerAccounts, TextGenerator,
    TitleSubject,
};

pub(crate) struct Texts {
    generator: TextGenerator<ServerAccounts>,
    attachments_dir: PathBuf,
}

impl Texts {
    /// Only the accounts of `providers` are used, so a server that offers the replay agent alone
    /// writes nothing.
    pub(crate) fn new(
        providers: Providers,
        settings: Arc<Settings>,
        git: Git,
        services: SourceProviders,
        paths: &DataPaths,
    ) -> Self {
        let accounts = ServerAccounts {
            providers,
            settings,
        };
        let titles = paths.provider_status_cache_dir.join("claude-title");
        Self {
            generator: TextGenerator::new(accounts, git, services, titles),
            attachments_dir: paths.attachments_dir.clone(),
        }
    }

    fn attachments(&self, attachments: &[ChatAttachment]) -> Vec<Attachment> {
        let path = |attachment| attachment_path(&self.attachments_dir, attachment);
        attachments
            .iter()
            .map(|attachment| Attachment::new(attachment, path(attachment)))
            .collect()
    }

    pub(crate) async fn title(&self, request: &TitleRequest) -> Result<String, String> {
        let origin = Origin {
            cwd: Path::new(&request.cwd),
            project: Some(&request.project_id),
            chat: Some(&request.model_selection),
        };
        let subject = TitleSubject {
            project_title: Some(&request.project_title),
            message: &request.message,
            attachments: &self.attachments(&request.attachments),
            previous_title: request.previous_title.as_deref(),
            fork_source: request.fork_source.as_ref().map(|source| ForkSource {
                title: &source.title,
                history: &source.history,
            }),
        };
        let title = self.generator.thread_title(origin, &subject).await;
        title.map_err(|error| error.to_string())
    }

    pub(crate) async fn branch_name(&self, request: &BranchNameRequest) -> Result<String, String> {
        let origin = Origin {
            cwd: Path::new(&request.cwd),
            project: Some(&request.project_id),
            chat: Some(&request.model_selection),
        };
        let subject = BranchSubject {
            message: &request.message,
            attachments: &self.attachments(&request.attachments),
        };
        let name = self.generator.branch_name(origin, &subject).await;
        name.map_err(|error| error.to_string())
    }

    /// `chat` is the model of the thread the commit is asked from. Dropping the future ends the
    /// program.
    pub(crate) async fn commit_message(
        &self,
        request: &CommitMessageRequest<'_>,
        project: Option<&ProjectId>,
        chat: Option<&ModelSelection>,
    ) -> Result<GeneratedCommitMessage, StackedError> {
        let origin = Origin {
            cwd: request.cwd,
            project,
            chat,
        };
        let changes = Changes {
            branch: request.branch,
            staged_summary: &request.staged_summary,
            staged_patch: &request.staged_patch,
            with_branch: request.include_branch,
        };
        let message = self.generator.commit_message(origin, &changes).await;
        let message = message.map_err(|error| StackedError::Host(Box::new(error)))?;
        Ok(GeneratedCommitMessage {
            subject: message.subject,
            body: message.body,
            branch: message.branch,
            conventional_commits: message.conventional_commits,
        })
    }
}
