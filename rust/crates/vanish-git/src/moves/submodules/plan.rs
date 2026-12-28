//! Which submodules the receiver checks out, decided before any branch or folder is touched.

use std::path::Path;

use super::declared::{Declaration, Declarations, is_safe_url, read_gitmodules, resolve_url};
use super::{display_path, refused, tree_gitlinks};
use crate::moves::error::MoveError;
use crate::moves::run::{Run, command};
use crate::vanish_project::{PROJECT_FILE_NAME, parse_project_file};
use crate::worktree::SubmoduleMode;

/// A submodule to clone: where, from where, and at which commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Planned {
    pub(super) name: String,
    pub(super) path: String,
    pub(super) commit: String,
    pub(super) url: String,
}

/// The submodules to check out in the new worktree.
#[derive(Debug, Default)]
pub(in crate::moves) struct Plan {
    pub(super) recursive: bool,
    pub(super) submodules: Vec<Planned>,
}

/// Plans the submodules of the working tree `snapshot`, which was made on `tip`. A change to a
/// submodule that would not be checked out here is refused, so that it is not lost.
pub(in crate::moves) async fn plan(
    run: Run<'_>,
    repository: &Path,
    snapshot: &str,
    tip: &str,
    branch: Option<&str>,
    setting: Option<SubmoduleMode>,
) -> Result<Plan, MoveError> {
    let gitlinks = tree_gitlinks(run, repository, snapshot).await?;
    if gitlinks.is_empty() {
        return Ok(Plan::default());
    }
    let committed = tree_gitlinks(run, repository, tip).await?;
    let declared = read_gitmodules(run, repository, snapshot).await?;
    let mode = match setting {
        Some(mode) => mode,
        None => project_mode(run, repository).await?,
    };
    let own = match mode {
        SubmoduleMode::None => None,
        _ => Some(Own::read(run, repository, branch).await?),
    };
    let mut submodules = Vec::new();
    let (mut skipped, mut opted_out) = (Vec::new(), Vec::new());
    for (path, commit) in &gitlinks {
        let is_changed = committed.get(path) != Some(commit);
        let Some(declaration) = declared.get(path) else {
            if is_changed {
                return Err(refused(format!(
                    "{path} is an embedded git repository without a .gitmodules entry and cannot be moved."
                )));
            }
            continue;
        };
        let raw_url = declaration.url()?;
        let Some(own) = &own else {
            skipped.extend(is_changed.then_some(path.as_str()));
            continue;
        };
        if own.opts_out(run, path, declaration).await? {
            opted_out.extend(is_changed.then_some(path.as_str()));
            continue;
        }
        let url = resolve_url(own.remote_url.as_deref(), raw_url, path, Some(repository))?;
        let url = own
            .replaced_url(run, path, declaration, &url)
            .await?
            .unwrap_or(url);
        submodules.push(Planned {
            name: declaration.name.clone(),
            path: path.clone(),
            commit: commit.clone(),
            url,
        });
    }
    if !skipped.is_empty() {
        return Err(refused(format!(
            "This move changes submodule {}, but worktree submodules are set to Skip here. Enable submodules in project settings, then move again.",
            skipped.join(", ")
        )));
    }
    if !opted_out.is_empty() {
        return Err(refused(format!(
            "This move changes submodule {}, which is configured with update = none. Commit the submodule change or override its update setting, then move again.",
            opted_out.join(", ")
        )));
    }
    refuse_overlaps(&submodules, "")?;
    Ok(Plan {
        recursive: mode == SubmoduleMode::Recursive,
        submodules,
    })
}

/// The project's own mode, from the commit checked out here: what arrives in the bundle does not
/// decide it.
async fn project_mode(run: Run<'_>, repository: &Path) -> Result<SubmoduleMode, MoveError> {
    let show = command(repository, ["show", &format!("HEAD:{PROJECT_FILE_NAME}")]).allow_failure();
    let file = match run.run(show).await {
        Err(MoveError::Cancelled) => return Err(MoveError::Cancelled),
        Ok(shown) if shown.exit_code == 0 && !shown.stdout_truncated => {
            parse_project_file(&shown.stdout)
        }
        Ok(_) | Err(_) => None,
    };
    Ok(file
        .and_then(|file| file.worktree_submodules)
        .unwrap_or(SubmoduleMode::Recursive))
}

/// What this repository itself says about its submodules. Its local config counts only for a
/// submodule that keeps its name: a name sent with the move must not pick another one's settings.
struct Own<'a> {
    repository: &'a Path,
    declared: Declarations,
    remote_url: Option<String>,
}

impl<'a> Own<'a> {
    async fn read(
        run: Run<'_>,
        repository: &'a Path,
        branch: Option<&str>,
    ) -> Result<Self, MoveError> {
        let declared = match read_gitmodules(run, repository, "HEAD").await {
            Err(MoveError::Cancelled) => return Err(MoveError::Cancelled),
            read => read.unwrap_or_default(),
        };
        let remote_url =
            if let Some(primary) = crate::moves::pack::primary_remote(run, repository).await? {
                Some(
                    run.text(repository, ["remote", "get-url", "--", &primary])
                        .await?,
                )
            } else {
                let configured = run.configured_remote(repository, branch).await?;
                let names = configured.into_iter().chain(["origin".to_owned()]);
                run.first_remote(repository, names)
                    .await?
                    .map(|(_, url)| url)
            };
        Ok(Self {
            repository,
            declared,
            remote_url,
        })
    }

    fn declaration(&self, path: &str, sent: &Declaration) -> Option<&Declaration> {
        self.declared.get(path).filter(|own| own.name == sent.name)
    }

    async fn config(&self, run: Run<'_>, args: &[&str]) -> Result<Option<String>, MoveError> {
        let args = ["config", "--local"]
            .into_iter()
            .chain(args.iter().copied());
        let value = run.answer(self.repository, args).await?;
        Ok(value.filter(|value| !value.is_empty()))
    }

    /// Whether `update = none` keeps the submodule out; the local config wins over the sent file.
    async fn opts_out(
        &self,
        run: Run<'_>,
        path: &str,
        sent: &Declaration,
    ) -> Result<bool, MoveError> {
        if self.declaration(path, sent).is_some() {
            let key = format!("submodule.{}.update", sent.name);
            let args = ["--includes", "--get", "--", &key];
            if let Some(update) = self.config(run, &args).await? {
                return Ok(update == "none");
            }
        }
        Ok(sent.update_none)
    }

    /// The address the local config replaces `url` with, while the move did not change it.
    async fn replaced_url(
        &self,
        run: Run<'_>,
        path: &str,
        sent: &Declaration,
        url: &str,
    ) -> Result<Option<String>, MoveError> {
        let is_unchanged = self
            .declaration(path, sent)
            .and_then(|own| own.url().ok())
            .and_then(|own| {
                resolve_url(self.remote_url.as_deref(), own, path, Some(self.repository)).ok()
            })
            .is_some_and(|own| own == url);
        if !is_unchanged {
            return Ok(None);
        }
        let key = format!("submodule.{}.url", sent.name);
        let local = self.config(run, &["--get", "--", &key]).await?;
        Ok(local.filter(|local| is_safe_url(local)))
    }
}

/// Refuses two submodules of which one would be checked out, or keep its git directory, inside
/// the other. File systems may ignore case.
pub(super) fn refuse_overlaps(submodules: &[Planned], prefix: &str) -> Result<(), MoveError> {
    let overlaps = |a: &str, b: &str| {
        let (a, b) = (a.to_lowercase(), b.to_lowercase());
        let within = |inner: &str, outer: &str| {
            inner
                .strip_prefix(outer)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        within(&a, &b) || within(&b, &a)
    };
    for (index, left) in submodules.iter().enumerate() {
        for right in &submodules[index + 1..] {
            let both = || {
                format!(
                    "Submodules {} and {}",
                    display_path(prefix, &left.path),
                    display_path(prefix, &right.path)
                )
            };
            if overlaps(&left.name, &right.name) {
                return Err(refused(format!(
                    "{} have overlapping Git metadata names ({} and {}).",
                    both(),
                    left.name,
                    right.name
                )));
            }
            if overlaps(&left.path, &right.path) {
                return Err(refused(format!(
                    "{} have overlapping checkout paths.",
                    both()
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_submodules_inside_each_other() {
        let planned = |name: &str, path: &str| Planned {
            name: name.to_owned(),
            path: path.to_owned(),
            commit: String::new(),
            url: String::new(),
        };
        let refusal = |pair: [Planned; 2]| {
            refuse_overlaps(&pair, "outer")
                .err()
                .map(|error| error.to_string())
        };
        assert_eq!(
            refusal([planned("foo", "a"), planned("Foo/hooks", "b")]).as_deref(),
            Some(
                "Submodules outer/a and outer/b have overlapping Git metadata names (foo and Foo/hooks)."
            )
        );
        assert_eq!(
            refusal([planned("x", "lib/a"), planned("y", "LIB")]).as_deref(),
            Some("Submodules outer/lib/a and outer/LIB have overlapping checkout paths.")
        );
        assert_eq!(
            refusal([planned("deps/a", "a"), planned("deps/ab", "ab")]),
            None
        );
    }
}
