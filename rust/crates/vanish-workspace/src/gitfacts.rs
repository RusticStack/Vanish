//! What Git knows about a workspace's files: their status and how often the last
//! commits touched them. Search ranks by both, and `status:` filters read the first.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::git::{self, Git};

/// Changed or new, as the original counted it for ranking and `status:modified`.
pub(crate) const MODIFIED: u8 = 1;
pub(crate) const UNTRACKED: u8 = 2;
pub(crate) const STAGED: u8 = 4;
/// Git reports the file at all; the others are unmodified.
pub(crate) const DIRTY: u8 = 8;

const TIMEOUT: Duration = Duration::from_secs(10);
const OUTPUT_MAX: usize = 8 * 1024 * 1024;
const RECENT_COMMITS: usize = 10;
/// Merges and bulk commits are passed over, up to this many commits in all.
const WALKED_COMMITS: &str = "64";
const BULK_COMMIT_FILES: usize = 50;

/// Keyed by path below the workspace root.
#[derive(Clone, Default)]
pub(crate) struct Facts {
    pub status: HashMap<Box<str>, u8>,
    pub recency: HashMap<Box<str>, u16>,
    /// The workspace is in a repository and `git status` did not answer.
    pub status_unknown: bool,
}

impl Facts {
    pub(crate) fn status_of(&self, path: &str) -> u8 {
        self.status.get(path).copied().unwrap_or(0)
    }

    pub(crate) fn recency_of(&self, path: &str) -> u16 {
        self.recency.get(path).copied().unwrap_or(0)
    }
}

pub(crate) struct Repository {
    /// The workspace's folder below the working tree, ending in `/` unless empty.
    pub prefix: String,
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
}

fn output(git: &dyn Git, root: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut all = vec!["-c", "core.fsmonitor=false", "--no-optional-locks"];
    all.extend_from_slice(args);
    git::collect(git, root, &all, b"", TIMEOUT, OUTPUT_MAX)
        .filter(|output| output.code == 0 && !output.truncated)
        .map(|output| output.stdout)
}

fn line(git: &dyn Git, root: &str, args: &[&str]) -> Option<String> {
    let out = output(git, root, args)?;
    let line = String::from_utf8_lossy(&out).trim().to_owned();
    (!line.is_empty()).then_some(line)
}

pub(crate) fn repository(git: &dyn Git, root: &str) -> Option<Repository> {
    let out = output(
        git,
        root,
        &[
            "rev-parse",
            "--show-prefix",
            "--absolute-git-dir",
            "--git-common-dir",
        ],
    )?;
    let text = String::from_utf8_lossy(&out);
    let mut lines = text.lines();
    let (prefix, git_dir, common_dir) = (lines.next()?, lines.next()?, lines.next()?);
    Some(Repository {
        prefix: prefix.to_owned(),
        git_dir: PathBuf::from(git_dir),
        common_dir: Path::new(root).join(common_dir),
    })
}

fn flags(index: u8, tree: u8) -> u8 {
    if (index, tree) == (b'?', b'?') {
        return DIRTY | MODIFIED | UNTRACKED;
    }
    // A conflict is neither staged nor modified.
    if index == b'U' || tree == b'U' || (index == tree && matches!(index, b'A' | b'D')) {
        return DIRTY;
    }
    let mut flags = DIRTY;
    if index != b' ' {
        flags |= STAGED;
    }
    if matches!(index, b'M' | b'A') || matches!(tree, b'M' | b'A' | b'R') {
        flags |= MODIFIED;
    }
    flags
}

/// The status of `paths`, or of the whole workspace when there are none.
pub(crate) fn status(
    git: &dyn Git,
    root: &str,
    repository: &Repository,
    paths: &[String],
) -> Option<HashMap<Box<str>, u8>> {
    let mut args = vec![
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--no-renames",
        "--ignore-submodules=all",
        "--",
    ];
    let specs: Vec<String> = paths.iter().map(|p| format!(":(literal){p}")).collect();
    if specs.is_empty() {
        args.push(".");
    }
    args.extend(specs.iter().map(String::as_str));
    let out = output(git, root, &args)?;
    Some(
        git::records(&out)
            .filter_map(|record| {
                let bytes = record.as_bytes();
                if bytes.len() < 4 || bytes[2] != b' ' {
                    return None;
                }
                let path = record.get(3..)?.strip_prefix(&repository.prefix)?;
                Some((path.into(), flags(bytes[0], bytes[1])))
            })
            .collect(),
    )
}

/// The commit the branch left its base at, when it has commits of its own.
fn branched_from(git: &dyn Git, root: &str, head: &str, branch: &str) -> Option<String> {
    let remote = line(
        git,
        root,
        &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"],
    )
    .and_then(|name| name.strip_prefix("refs/remotes/origin/").map(str::to_owned));
    let configured = line(git, root, &["config", "--get", "init.defaultBranch"]);
    let names: Vec<&str> = remote
        .iter()
        .chain(&configured)
        .map(String::as_str)
        .chain(["main", "master"])
        .collect();
    let refs: Vec<String> = names
        .iter()
        .flat_map(|name| {
            [
                format!("refs/remotes/origin/{name}"),
                format!("refs/heads/{name}"),
            ]
        })
        .collect();
    let mut args = vec!["for-each-ref", "--format=%(refname)"];
    args.extend(refs.iter().map(String::as_str));
    let found = output(git, root, &args)?;
    let found = String::from_utf8_lossy(&found);
    let (at, base) = refs
        .iter()
        .enumerate()
        .find(|(_, name)| found.lines().any(|line| line == *name))?;
    if branch == names[at / 2] {
        return None;
    }
    line(git, root, &["merge-base", "HEAD", base]).filter(|merge_base| merge_base != head)
}

/// How many of the last commits touched each file. On a branch, only its own commits.
pub(crate) fn recency(git: &dyn Git, root: &str) -> HashMap<Box<str>, u16> {
    let mut scores = HashMap::new();
    let Some(out) = output(git, root, &["rev-parse", "HEAD", "--abbrev-ref", "HEAD"]) else {
        return scores;
    };
    let text = String::from_utf8_lossy(&out);
    let mut lines = text.lines();
    let (Some(head), Some(branch)) = (lines.next(), lines.next()) else {
        return scores;
    };
    let hidden = branched_from(git, root, head, branch).map(|commit| format!("^{commit}"));
    let mut args = vec![
        "log",
        "-n",
        WALKED_COMMITS,
        "--no-renames",
        "--no-show-signature",
        "--name-only",
        "--relative",
        "-z",
        "--format=%x01%P",
        "HEAD",
    ];
    args.extend(hidden.as_deref());
    let Some(out) = output(git, root, &args) else {
        return scores;
    };
    let mut counted = 0;
    for commit in out.split(|&b| b == 1).skip(1) {
        let mut records = commit.split(|&b| b == 0);
        let parents = records.next().unwrap_or_default();
        if parents.contains(&b' ') {
            continue;
        }
        let files: Vec<_> = records
            .map(|name| name.strip_prefix(b"\n").unwrap_or(name))
            .filter(|name| !name.is_empty())
            .collect();
        if files.len() > BULK_COMMIT_FILES {
            continue;
        }
        for file in files {
            let count: &mut u16 = scores
                .entry(String::from_utf8_lossy(file).into_owned().into_boxed_str())
                .or_default();
            *count += 1;
        }
        counted += 1;
        if counted == RECENT_COMMITS {
            break;
        }
    }
    scores
}
