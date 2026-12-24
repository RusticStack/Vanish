//! What the turns of a chat changed (`CheckpointDiffQuery.ts`): the patch between two checkpoints
//! of its folder, and one for each further repository.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use vanish_contracts::{
    CheckpointScopeId, OrchestrationGetFullThreadDiffResult as TurnDiff,
    OrchestrationV2Checkpoint as Checkpoint, OrchestrationV2CheckpointScope as Scope,
    OrchestrationV2CheckpointScopeKind as ScopeKind, OrchestrationV2CheckpointStatus as Status,
    OrchestrationV2RunStatus as RunStatus, RunId, ThreadId, ThreadTurnRepositoryDiff,
};
use vanish_core::effects::{checkpoint_refs_of, nested_checkpoint_paths};
use vanish_core::model::Error as StoreError;
use vanish_core::store::{Store, reads};
use vanish_git::VcsError;
use vanish_git::binary_format::collapse_binary_patches;
use vanish_git::checkpoint::{
    AuthoredPathsInput, Checkpoints, DIFF_MAX_OUTPUT_BYTES, DiffFormat, DiffInput, FileSummary,
    is_git_import, parse_numstat,
};
use vanish_workspace::paths;

const TRUNCATED: &str = "\n\n[truncated]";
/// Windows limits a command line to 32,767 characters. Leaves room for the rest of git's arguments.
const MAX_PATHSPEC_CHARS: usize = 24_000;

#[derive(Debug, thiserror::Error)]
pub(crate) enum DiffError {
    #[error(transparent)]
    Git(#[from] VcsError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("Checkpoint invariant violation: Thread '{0}' not found.")]
    ThreadNotFound(ThreadId),
    #[error("Checkpoint invariant violation: Workspace path missing for thread '{0}'.")]
    WorkspaceMissing(ThreadId),
    #[error(
        "Checkpoint unavailable for thread {thread} turn {requested}: Turn diff range exceeds \
         current turn count: requested {requested}, current {available}."
    )]
    OutOfRange {
        thread: ThreadId,
        requested: u64,
        available: u64,
    },
    #[error(
        "Checkpoint unavailable for thread {thread} turn {turn}: Checkpoint ref is unavailable \
         for turn {turn}."
    )]
    RefUnavailable { thread: ThreadId, turn: u64 },
}

pub(crate) struct Range {
    pub(crate) thread: ThreadId,
    pub(crate) from: u64,
    pub(crate) to: u64,
    pub(crate) ignore_whitespace: bool,
}

struct Context {
    /// Runs that ended with a checkpoint, which makes them turns with a diff.
    ended: HashSet<RunId>,
    scopes: Vec<Scope>,
    checkpoints: Vec<Checkpoint>,
}

impl Context {
    fn is_turn(&self, checkpoint: &Checkpoint) -> bool {
        checkpoint
            .run_id
            .as_ref()
            .is_some_and(|run| self.ended.contains(run))
    }
}

fn is_ended(status: RunStatus) -> bool {
    matches!(
        status,
        RunStatus::Completed | RunStatus::Interrupted | RunStatus::Cancelled | RunStatus::Failed
    )
}

/// Paths in groups that each fit on a command line.
fn batches(files: &[FileSummary]) -> Vec<Vec<String>> {
    let mut batches = Vec::new();
    let mut batch: Vec<String> = Vec::new();
    let mut length = 0;
    for file in files {
        let paths = file.previous_path.iter().chain([&file.path]);
        let size: usize = paths.clone().map(|path| path.len() + 16).sum();
        if !batch.is_empty() && length + size > MAX_PATHSPEC_CHARS {
            batches.push(std::mem::take(&mut batch));
            length = 0;
        }
        batch.extend(paths.cloned());
        length += size;
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    batches
}

/// Only turns that changed a repository are recorded there, each with the baseline before it, so
/// the range runs from its first record to its last turn checkpoint inside the range.
fn repository_range<'a>(
    checkpoints: &'a [Checkpoint],
    scope: &CheckpointScopeId,
    range: &Range,
) -> Option<(&'a Checkpoint, &'a Checkpoint)> {
    let mut ready: Vec<&Checkpoint> = checkpoints
        .iter()
        .filter(|checkpoint| {
            checkpoint.scope_id == *scope
                && checkpoint.status == Status::Ready
                && (range.from..=range.to).contains(&checkpoint.ordinal_within_scope)
        })
        .collect();
    ready.sort_by_key(|checkpoint| checkpoint.ordinal_within_scope);
    let from = *ready.first()?;
    let to = *ready
        .iter()
        .rfind(|checkpoint| checkpoint.run_id.is_some())?;
    (from.id != to.id).then_some((from, to))
}

/// The way from one folder to another, with forward slashes.
fn relative(from: &str, to: &str) -> String {
    if let Some(below) = paths::relative_within(from, to) {
        return below.replace('\\', "/");
    }
    let mut base = from.to_owned();
    let mut up = String::new();
    while !paths::is_root(&base) {
        base = paths::parent(&base);
        up.push_str("../");
        if let Some(below) = paths::relative_within(&base, to) {
            return format!("{up}{}", below.replace('\\', "/"));
        }
    }
    to.to_owned()
}

struct Comparison {
    cwd: PathBuf,
    from: String,
    to: String,
    ignore_whitespace: bool,
    exclude: Vec<String>,
}

impl Comparison {
    fn input(&self) -> DiffInput {
        DiffInput {
            cwd: self.cwd.clone(),
            from_checkpoint_ref: self.from.clone(),
            to_checkpoint_ref: self.to.clone(),
            ignore_whitespace: self.ignore_whitespace,
            exclude_paths: self.exclude.clone(),
            ..DiffInput::default()
        }
    }

    fn numstat(&self) -> DiffInput {
        DiffInput {
            format: DiffFormat::Numstat,
            ..self.input()
        }
    }
}

pub(crate) struct Diffs {
    pub(crate) store: Store,
    pub(crate) checkpoints: Checkpoints,
}

impl Diffs {
    async fn context(&self, thread: &ThreadId) -> Result<Context, DiffError> {
        let id = thread.clone();
        let read = self.store.read(move |conn| {
            if reads::thread(conn, &id)?.is_none() {
                return Ok(None);
            }
            Ok(Some(Context {
                ended: reads::runs(conn, &id)?
                    .into_iter()
                    .filter(|run| is_ended(run.status))
                    .map(|run| run.id)
                    .collect(),
                scopes: reads::checkpoint_scopes(conn, &id)?,
                checkpoints: reads::checkpoints(conn, &id)?,
            }))
        });
        read.await?
            .ok_or_else(|| DiffError::ThreadNotFound(thread.clone()))
    }

    /// What a pull or rebase brought in is not the turn's work. `None` keeps every changed file.
    async fn retained(&self, comparison: &Comparison) -> Option<Vec<FileSummary>> {
        let authored = self
            .checkpoints
            .authored_paths(&AuthoredPathsInput {
                cwd: comparison.cwd.clone(),
                from_checkpoint_ref: comparison.from.clone(),
                to_checkpoint_ref: comparison.to.clone(),
                range: None,
            })
            .await
            .ok()
            .flatten()?;
        let numstat = self.checkpoints.diff(&comparison.numstat()).await.ok()?;
        let files = parse_numstat(&numstat);
        let all = files.len();
        let retained: Vec<_> = files
            .into_iter()
            .filter(|file| !is_git_import(file, Some(&authored)))
            .collect();
        (retained.len() < all).then_some(retained)
    }

    /// The files are chosen before the patch is made, so what was pulled in cannot use the limit up.
    async fn patch(&self, comparison: &Comparison, max_bytes: usize) -> Result<String, VcsError> {
        let batches = match self.retained(comparison).await {
            Some(files) => batches(&files).into_iter().map(Some).collect(),
            None => vec![None],
        };
        let mut diff = String::new();
        let mut remaining = max_bytes;
        for file_paths in batches {
            let raw = self
                .checkpoints
                .diff(&DiffInput {
                    file_paths,
                    // One more byte tells an exact fit from a cut patch.
                    max_output_bytes: Some(remaining + 1),
                    ..comparison.input()
                })
                .await?;
            let cut = raw.len() > remaining;
            let patch = collapse_binary_patches(raw);
            diff.push_str(&patch);
            if cut {
                diff.truncate(diff.floor_char_boundary(max_bytes.saturating_sub(TRUNCATED.len())));
                diff.push_str(TRUNCATED);
                break;
            }
            remaining = remaining.saturating_sub(patch.len());
        }
        Ok(diff)
    }

    /// Line counts find the few repositories a turn changed before any patch is made; their
    /// patches share what the chat's own patch left.
    async fn repositories(
        &self,
        context: &Context,
        cwd: &str,
        range: &Range,
        nested: &HashMap<CheckpointScopeId, Vec<String>>,
        own: &mut String,
    ) -> Vec<ThreadTurnRepositoryDiff> {
        let mut remaining = DIFF_MAX_OUTPUT_BYTES.saturating_sub(own.len());
        let mut found: Vec<ThreadTurnRepositoryDiff> = Vec::new();
        if remaining <= TRUNCATED.len() && own.ends_with(TRUNCATED) {
            return found;
        }
        for scope in &context.scopes {
            let Some(repository_path) = &scope.repository_path else {
                continue;
            };
            let Some((from, to)) = repository_range(&context.checkpoints, &scope.id, range) else {
                continue;
            };
            let comparison = Comparison {
                cwd: PathBuf::from(&scope.cwd),
                from: from.r#ref.to_string(),
                to: to.r#ref.to_string(),
                ignore_whitespace: range.ignore_whitespace,
                exclude: nested.get(&scope.id).cloned().unwrap_or_default(),
            };
            let unavailable = |error: &VcsError| {
                tracing::warn!(scope = %scope.id, %error, "no diff of a repository");
            };
            match self.checkpoints.diff(&comparison.numstat()).await {
                Ok(numstat) if numstat.is_empty() => continue,
                Ok(_) => {}
                Err(error) => {
                    unavailable(&error);
                    continue;
                }
            }
            // A section of only the marker cannot be parsed, so the last patch says that
            // something is left out.
            if remaining <= TRUNCATED.len() {
                let last = found.last_mut().map_or(&mut *own, |last| &mut last.diff);
                if last.ends_with(TRUNCATED) {
                    break;
                }
                if self
                    .retained(&comparison)
                    .await
                    .is_some_and(|files| files.is_empty())
                {
                    continue;
                }
                last.push_str(TRUNCATED);
                break;
            }
            let diff = match self.patch(&comparison, remaining).await {
                Ok(diff) if diff.is_empty() => continue,
                Ok(diff) => diff,
                Err(error) => {
                    unavailable(&error);
                    continue;
                }
            };
            remaining = remaining.saturating_sub(diff.len());
            found.push(ThreadTurnRepositoryDiff {
                name: scope
                    .label
                    .clone()
                    .unwrap_or_else(|| paths::basename(&scope.cwd).to_owned()),
                repository_path: repository_path.clone(),
                relative_path: relative(cwd, &scope.cwd),
                diff,
            });
        }
        found
    }

    /// The checkpoint a range starts from.
    async fn start(
        &self,
        context: &Context,
        range: &Range,
        to: &Checkpoint,
        scope: &Scope,
    ) -> Result<Option<String>, DiffError> {
        let cwd = Path::new(&scope.cwd);
        let kept = async |checkpoint: &Checkpoint| {
            checkpoint.status == Status::Ready
                || self
                    .checkpoints
                    .has_ref(cwd, checkpoint.r#ref.as_ref())
                    .await
                    .unwrap_or(false)
        };
        if range.from > 0 {
            // A capture compares with the ordinal before it in its scope, even when that belongs to
            // a stopped run, to no run, or to one whose ref was captured later.
            if range.to == range.from + 1 {
                let parent = context.checkpoints.iter().find(|checkpoint| {
                    checkpoint.status != Status::Stale
                        && checkpoint.scope_id == to.scope_id
                        && checkpoint.ordinal_within_scope + 1 == to.ordinal_within_scope
                });
                if let Some(parent) = parent
                    && kept(parent).await
                {
                    return Ok(Some(parent.r#ref.to_string()));
                }
            }
            let ready = context.checkpoints.iter().find(|checkpoint| {
                checkpoint.status == Status::Ready
                    && checkpoint.app_run_ordinal == Some(range.from)
                    && context.is_turn(checkpoint)
            });
            if let Some(ready) = ready {
                return Ok(Some(ready.r#ref.to_string()));
            }
        } else {
            let first = context
                .scopes
                .iter()
                .find(|scope| scope.kind == ScopeKind::RootRun);
            let Some(first) = first else {
                return Ok(None);
            };
            let baseline = format!("{}0", checkpoint_refs_of(&first.id));
            let failed = context.checkpoints.iter().any(|checkpoint| {
                checkpoint.scope_id == first.id
                    && checkpoint.ordinal_within_scope == 0
                    && matches!(checkpoint.status, Status::Missing | Status::Error)
            });
            // A lookup that fails must not drop the baseline: that would give a partial diff.
            if !failed || self.checkpoints.has_ref(cwd, &baseline).await? {
                return Ok(Some(baseline));
            }
        }
        let mut candidates: Vec<&Checkpoint> = context
            .checkpoints
            .iter()
            .filter(|checkpoint| {
                checkpoint.scope_id == scope.id
                    && checkpoint.status != Status::Stale
                    && checkpoint.ordinal_within_scope < to.ordinal_within_scope
                    && checkpoint
                        .run_id
                        .as_ref()
                        .map_or(range.from == 0, |run| context.ended.contains(run))
                    && if range.from == 0 {
                        checkpoint.ordinal_within_scope > 0
                    } else {
                        checkpoint.app_run_ordinal == Some(range.from)
                    }
            })
            .collect();
        candidates.sort_by_key(|checkpoint| checkpoint.ordinal_within_scope);
        for candidate in candidates {
            if kept(candidate).await {
                return Ok(Some(candidate.r#ref.to_string()));
            }
        }
        Ok(None)
    }

    pub(crate) async fn between(&self, range: Range) -> Result<TurnDiff, DiffError> {
        let answer = |diff: String, repositories| TurnDiff {
            from_turn_count: range.from,
            to_turn_count: range.to,
            thread_id: range.thread.clone(),
            diff,
            repositories,
        };
        if range.from == range.to {
            return Ok(answer(String::new(), None));
        }
        let context = self.context(&range.thread).await?;
        // A folder that is not a repository records missing checkpoints; its turns still exist, for
        // the repositories inside it.
        let turns = || {
            context.checkpoints.iter().filter(|checkpoint| {
                matches!(checkpoint.status, Status::Ready | Status::Missing)
                    && checkpoint.app_run_ordinal.is_some()
                    && context.is_turn(checkpoint)
            })
        };
        let available = turns()
            .filter_map(|checkpoint| checkpoint.app_run_ordinal)
            .max()
            .unwrap_or(0);
        if range.to > available {
            return Err(DiffError::OutOfRange {
                thread: range.thread,
                requested: range.to,
                available,
            });
        }
        let unavailable = |turn| DiffError::RefUnavailable {
            thread: range.thread.clone(),
            turn,
        };
        let to = turns()
            .find(|checkpoint| checkpoint.app_run_ordinal == Some(range.to))
            .ok_or_else(|| unavailable(range.to))?;
        let scope = context
            .scopes
            .iter()
            .find(|scope| scope.id == to.scope_id)
            .ok_or_else(|| DiffError::WorkspaceMissing(range.thread.clone()))?;
        let tracks_repositories = context
            .scopes
            .iter()
            .any(|scope| scope.repository_path.is_some());
        let nested = if tracks_repositories {
            // A folder that became a repository after the range still belongs to the chat's patch.
            let scopes: Vec<&Scope> = std::iter::once(scope)
                .chain(context.scopes.iter().filter(|scope| {
                    scope.repository_path.is_some()
                        && context.checkpoints.iter().any(|checkpoint| {
                            checkpoint.scope_id == scope.id
                                && checkpoint.run_id.is_some()
                                && checkpoint.ordinal_within_scope <= range.to
                        })
                }))
                .collect();
            nested_checkpoint_paths(&scopes).await
        } else {
            HashMap::new()
        };
        let mut diff = String::new();
        if to.status == Status::Ready {
            let from = self
                .start(&context, &range, to, scope)
                .await?
                .ok_or_else(|| unavailable(range.from))?;
            let comparison = Comparison {
                cwd: PathBuf::from(&scope.cwd),
                from,
                to: to.r#ref.to_string(),
                ignore_whitespace: range.ignore_whitespace,
                exclude: nested.get(&scope.id).cloned().unwrap_or_default(),
            };
            diff = self.patch(&comparison, DIFF_MAX_OUTPUT_BYTES).await?;
        }
        let repositories = if tracks_repositories {
            Some(
                self.repositories(&context, &scope.cwd, &range, &nested, &mut diff)
                    .await,
            )
        } else {
            None
        };
        Ok(answer(diff, repositories))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FileSummary {
        FileSummary {
            path: path.to_owned(),
            previous_path: None,
            additions: 1,
            deletions: 0,
        }
    }

    #[test]
    fn paths_are_split_to_fit_a_command_line() {
        let files: Vec<_> = (0..300).map(|at| file(&format!("{at:0>100}"))).collect();
        let batches = batches(&files);
        assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), 300);
        assert!(batches.len() > 1);
        assert!(
            batches
                .iter()
                .all(|batch| batch.len() * 116 <= MAX_PATHSPEC_CHARS)
        );
    }

    #[test]
    fn the_way_to_a_sibling_goes_up() {
        assert_eq!(relative("C:/a/b", "C:/a/b/c"), "c");
        assert_eq!(relative("C:/a/b", "C:/a/d/e"), "../d/e");
    }
}
