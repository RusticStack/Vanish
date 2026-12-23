//! Both sides of one file of a diff, for expanding its unchanged lines.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use tokio::io::AsyncReadExt as _;
use tokio_util::sync::CancellationToken;

use super::commits::BaseBranches;
use super::preview::Reviewer;
use super::types::{ChangeType, FileContents, FileContentsInput, SourceKind};
use crate::commit::canonical;
use crate::decode;
use crate::error::GitCommandError;
use crate::exec::{Call, DriverError, pattern};
use crate::paths;

const MAX_BYTES: usize = 1024 * 1024;

fn file_error(input: &FileContentsInput, detail: impl Into<String>) -> DriverError {
    GitCommandError {
        command: "git".to_owned(),
        ..GitCommandError::new(
            "GitVcsDriver.getReviewDiffFileContents",
            Path::new(&input.cwd),
            detail,
        )
    }
    .into()
}

fn working_tree_error(
    input: &FileContentsInput,
    stage: &str,
    detail: impl Into<String>,
) -> DriverError {
    GitCommandError {
        command: stage.to_owned(),
        ..GitCommandError::new(
            &format!("GitVcsDriver.getReviewDiffFileContents.workingTree.{stage}"),
            Path::new(&input.cwd),
            detail,
        )
    }
    .into()
}

impl<B: BaseBranches> Reviewer<B> {
    /// The old and new contents of a changed file.
    ///
    /// # Errors
    /// If a side cannot be read, is binary or too large, or lies outside the repository.
    pub async fn file_contents(
        &self,
        input: &FileContentsInput,
        cancel: &CancellationToken,
    ) -> Result<FileContents, DriverError> {
        let cwd = Path::new(&input.cwd);
        let call = Call::new(
            "GitVcsDriver.getReviewDiffFileContents.repositoryRoot",
            cwd,
            ["rev-parse", "--show-toplevel"],
        );
        let top = self.driver.stdout(call, cancel).await?;
        let top = top.strip_suffix('\n').unwrap_or(&top);
        if top.is_empty() {
            return Err(file_error(
                input,
                "Could not resolve the Git repository root.",
            ));
        }
        let root = PathBuf::from(top);

        if input.source_kind == SourceKind::Commit {
            let Some(head) = input.head_ref.as_deref() else {
                return Err(file_error(input, "Selected commit is no longer available."));
            };
            let commit = self.review_commit(cwd, head, cancel).await?;
            if input.base_ref.as_deref() != Some(commit.parent.as_str()) {
                return Err(file_error(
                    input,
                    "Selected commit changed. Refresh the comparison.",
                ));
            }
            let old = async {
                if input.change_type == ChangeType::New {
                    return Ok(String::new());
                }
                self.file_at(input, &commit.parent, &input.old_path, cancel)
                    .await
            };
            let new = async {
                if input.change_type == ChangeType::Deleted {
                    return Ok(String::new());
                }
                self.file_at(input, &commit.sha, &input.new_path, cancel)
                    .await
            };
            let (old_contents, new_contents) = tokio::try_join!(old, new)?;
            return Ok(FileContents {
                old_contents,
                new_contents,
            });
        }

        let working_tree = input.source_kind == SourceKind::WorkingTree;
        let old_revision = if working_tree {
            input.base_ref.clone().unwrap_or_else(|| "HEAD".to_owned())
        } else {
            self.merge_base(cwd, None, input.base_ref.as_deref(), cancel)
                .await?
                .merge_base
                .unwrap_or_else(|| "HEAD".to_owned())
        };
        let old = async {
            if input.change_type == ChangeType::New {
                return Ok(String::new());
            }
            self.file_at(input, &old_revision, &input.old_path, cancel)
                .await
        };
        let new = async {
            if input.change_type == ChangeType::Deleted {
                return Ok(String::new());
            }
            if working_tree {
                self.working_tree_file(input, &root, cancel).await
            } else {
                let head = input.head_ref.as_deref().unwrap_or("HEAD");
                self.file_at(input, head, &input.new_path, cancel).await
            }
        };
        let (old_contents, new_contents) = tokio::try_join!(old, new)?;
        Ok(FileContents {
            old_contents,
            new_contents,
        })
    }

    async fn file_at(
        &self,
        input: &FileContentsInput,
        revision: &str,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<String, DriverError> {
        let spec = format!("{revision}:{path}");
        let call = Call::new(
            "GitVcsDriver.getReviewDiffFileContents.revision",
            Path::new(&input.cwd),
            ["show", "--end-of-options", &spec],
        )
        .max_output(MAX_BYTES);
        let contents = self.driver.stdout(call, cancel).await?;
        if contents.contains('\0') {
            return Err(file_error(
                input,
                format!("Cannot expand binary file '{path}'."),
            ));
        }
        Ok(contents)
    }

    async fn working_tree_file(
        &self,
        input: &FileContentsInput,
        root: &Path,
        cancel: &CancellationToken,
    ) -> Result<String, DriverError> {
        let path = &input.new_path;
        let outside = format!("Diff file '{path}' resolves outside the review workspace.");
        let requested = paths::resolve(root, path);
        if !paths::is_within(root, &requested) {
            return Err(working_tree_error(input, "path.resolve", outside));
        }
        let (Ok(real_root), Ok(target)) = tokio::join!(canonical(root), canonical(&requested))
        else {
            return Err(working_tree_error(
                input,
                "fs.realPath",
                format!("Could not resolve diff file '{path}'."),
            ));
        };
        if !paths::is_within(&real_root, &target) {
            return Err(working_tree_error(input, "fs.realPath", outside));
        }
        if self.protected.contains(&target).await {
            return Err(working_tree_error(
                input,
                "fs.realPath",
                format!("Diff file '{path}' is not available."),
            ));
        }
        let inspect_error = || {
            working_tree_error(
                input,
                "fs.stat",
                format!("Could not inspect diff file '{path}'."),
            )
        };
        let info = tokio::fs::metadata(&target)
            .await
            .map_err(|_| inspect_error())?;
        if !info.is_file() {
            return Err(working_tree_error(
                input,
                "fs.stat",
                format!("Diff path '{path}' is not a file."),
            ));
        }
        let too_large = || {
            working_tree_error(
                input,
                "fs.stat",
                format!("Diff file '{path}' exceeds the 1 MB expansion limit."),
            )
        };
        if info.len() > MAX_BYTES as u64 {
            return Err(too_large());
        }
        let read_error = |_: std::io::Error| {
            working_tree_error(
                input,
                "fs.readFile",
                format!("Could not read diff file '{path}'."),
            )
        };
        let mut bytes = Vec::new();
        tokio::fs::File::open(&target)
            .await
            .map_err(read_error)?
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(read_error)?;
        // It grew since it was measured.
        if bytes.len() > MAX_BYTES {
            return Err(too_large());
        }
        if bytes.contains(&0) {
            return Err(working_tree_error(
                input,
                "fs.readFile",
                format!("Cannot expand binary file '{path}'."),
            ));
        }
        let contents = decode::git_text(bytes, false);
        self.collapse_ident(input, root, contents, cancel).await
    }

    /// Undoes `$Id:` expansion, when git would on the way in.
    async fn collapse_ident(
        &self,
        input: &FileContentsInput,
        root: &Path,
        contents: String,
        cancel: &CancellationToken,
    ) -> Result<String, DriverError> {
        // Git's ident clean step: `$Id:` up to the next `$` on the same line.
        static KEYWORD: LazyLock<Option<Regex>> = LazyLock::new(|| pattern(r"\$Id:[^$\n]*\$"));
        let Some(keyword) = KEYWORD.as_ref() else {
            return Ok(contents);
        };
        if !keyword.is_match(&contents) {
            return Ok(contents);
        }
        let collapsed = keyword.replace_all(&contents, regex::NoExpand("$Id$"));
        let path = input.new_path.as_str();
        let call = Call::new(
            "GitVcsDriver.getReviewDiffFileContents.workingTree.ident",
            root,
            ["check-attr", "-z", "ident", "filter", "--", path],
        );
        // `check-attr` reports both boolean `ident` and literal `ident=set` as "set".
        let attributes = self.driver.stdout(call, cancel).await?;
        let attributes: Vec<&str> = attributes.split('\0').collect();
        if attributes.get(2) != Some(&"set") || attributes.get(5) != Some(&"unspecified") {
            return Ok(contents);
        }
        // A literal `filter=unspecified` looks the same as no filter.
        let call = Call::new(
            "GitVcsDriver.getReviewDiffFileContents.workingTree.filters",
            root,
            [
                "config",
                "--name-only",
                "--get-regexp",
                r"^filter\.unspecified\.",
            ],
        )
        .allow_failure();
        let filters = self.driver.run(call, cancel).await?;
        if filters.exit_code != 1 || !filters.stdout.is_empty() {
            return Ok(contents);
        }
        // A keyword that cannot overlap shows that ident conversion runs once on the file.
        let path_arg = format!("--path={path}");
        let hash = |operation: &'static str, probe: &str| {
            Call::new(operation, root, ["hash-object", "--stdin", &path_arg]).stdin(probe)
        };
        let (expanded, plain) = tokio::try_join!(
            self.driver.stdout(
                hash(
                    "GitVcsDriver.getReviewDiffFileContents.workingTree.canonicalHash",
                    "$Id: probe $"
                ),
                cancel
            ),
            self.driver.stdout(
                hash(
                    "GitVcsDriver.getReviewDiffFileContents.workingTree.collapsedHash",
                    "$Id$"
                ),
                cancel
            ),
        )?;
        if expanded == plain {
            Ok(collapsed.into_owned())
        } else {
            Ok(contents)
        }
    }
}
