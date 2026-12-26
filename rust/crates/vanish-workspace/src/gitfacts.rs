//! What Git knows about a workspace's files: their status and how often the last
//! commits touched them. Search ranks by both, and `status:` filters read the first.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::git::{self, Git};

/// Changed or new, for ranking and `status:modified`.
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

fn output_str(git: &dyn Git, root: &str, args: &[&str]) -> Option<String> {
    let out = output(git, root, args)?;
    let line = String::from_utf8_lossy(&out).trim().to_owned();
    (!line.is_empty()).then_some(line)
}

pub(crate) fn repository(git: &dyn Git, root: &str) -> Option<Repository> {
    repository_and_head(git, root).0
}

/// Resolves repository layout and `HEAD` in one `rev-parse`; falls back on unborn `HEAD`.
pub(crate) fn repository_and_head(
    git: &dyn Git,
    root: &str,
) -> (Option<Repository>, Option<(String, String)>) {
    if let Some(out) = output(
        git,
        root,
        &[
            "rev-parse",
            "--show-prefix",
            "--absolute-git-dir",
            "--git-common-dir",
            "HEAD",
            "--abbrev-ref",
            "HEAD",
        ],
    ) {
        let text = String::from_utf8_lossy(&out);
        let mut lines = text.lines();
        if let (Some(prefix), Some(git_dir), Some(common_dir), Some(head), Some(branch)) = (
            lines.next(),
            lines.next(),
            lines.next(),
            lines.next(),
            lines.next(),
        ) {
            return (
                Some(Repository {
                    prefix: prefix.to_owned(),
                    git_dir: PathBuf::from(git_dir),
                    common_dir: Path::new(root).join(common_dir),
                }),
                Some((head.to_owned(), branch.to_owned())),
            );
        }
    }
    let out = output(
        git,
        root,
        &[
            "rev-parse",
            "--show-prefix",
            "--absolute-git-dir",
            "--git-common-dir",
        ],
    );
    let repository = out.and_then(|out| {
        let text = String::from_utf8_lossy(&out);
        let mut lines = text.lines();
        let (prefix, git_dir, common_dir) = (lines.next()?, lines.next()?, lines.next()?);
        Some(Repository {
            prefix: prefix.to_owned(),
            git_dir: PathBuf::from(git_dir),
            common_dir: Path::new(root).join(common_dir),
        })
    });
    (repository, None)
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

/// Raw `git status` bytes so the call can run before `repository()` resolves the prefix.
pub(crate) fn status_output(git: &dyn Git, root: &str, paths: &[String]) -> Option<Vec<u8>> {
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
    output(git, root, &args)
}

pub(crate) fn parse_status(out: &[u8], repository: &Repository) -> HashMap<Box<str>, u8> {
    git::records(out)
        .filter_map(|record| {
            let bytes = record.as_bytes();
            if bytes.len() < 4 || bytes[2] != b' ' {
                return None;
            }
            let path = record.get(3..)?.strip_prefix(&repository.prefix)?;
            Some((path.into(), flags(bytes[0], bytes[1])))
        })
        .collect()
}

/// The status of `paths`, or of the whole workspace when there are none.
pub(crate) fn status(
    git: &dyn Git,
    root: &str,
    repository: &Repository,
    paths: &[String],
) -> Option<HashMap<Box<str>, u8>> {
    let out = status_output(git, root, paths)?;
    Some(parse_status(&out, repository))
}

/// Reads `root/.git/HEAD` (or a worktree's gitfile) only to decide whether to start `git log` early.
fn likely_default_head(root: &str) -> bool {
    let dot_git = Path::new(root).join(".git");
    let head_path = if dot_git.is_dir() {
        dot_git.join("HEAD")
    } else if let Ok(bytes) = std::fs::read(&dot_git)
        && let Some(dir) = String::from_utf8_lossy(&bytes)
            .trim_end_matches(['\r', '\n'])
            .strip_prefix("gitdir: ")
    {
        Path::new(root).join(dir).join("HEAD")
    } else {
        return false;
    };
    let Ok(bytes) = std::fs::read(head_path) else {
        return false;
    };
    let text = String::from_utf8_lossy(&bytes);
    matches!(
        text.trim_end_matches(['\r', '\n']),
        "ref: refs/heads/main" | "ref: refs/heads/master"
    )
}

fn read_log(git: &dyn Git, root: &str, hidden: Option<&str>) -> Option<Vec<u8>> {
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
    let exclude = hidden.map(|commit| format!("^{commit}"));
    args.extend(exclude.as_deref());
    output(git, root, &args)
}

fn parse_recency(out: &[u8]) -> HashMap<Box<str>, u16> {
    let mut scores = HashMap::new();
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
            if let Ok(name) = std::str::from_utf8(file)
                && let Some(count) = scores.get_mut(name)
            {
                *count += 1;
                continue;
            }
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

pub(crate) struct RecencyInputs {
    default_found: Option<Vec<u8>>,
    early_log: Option<Vec<u8>>,
}

const DEFAULT_REFS: [&str; 5] = [
    "refs/remotes/origin/HEAD",
    "refs/remotes/origin/main",
    "refs/heads/main",
    "refs/remotes/origin/master",
    "refs/heads/master",
];

/// Runs the `HEAD`-independent queries of [`recency`] so they overlap the workspace walk.
pub(crate) fn recency_inputs(git: &dyn Git, root: &str) -> RecencyInputs {
    let speculate_log = likely_default_head(root);
    let (default_found, early_log) = std::thread::scope(|scope| {
        let default_found = scope.spawn(|| {
            let mut args = vec![
                "for-each-ref",
                "--format=%(refname)%00%(objectname)%00%(symref)",
            ];
            args.extend_from_slice(&DEFAULT_REFS);
            output(git, root, &args)
        });
        let early_log = speculate_log.then(|| scope.spawn(|| read_log(git, root, None)));
        (
            default_found.join().ok().flatten(),
            early_log.and_then(|handle| handle.join().ok().flatten()),
        )
    });
    RecencyInputs {
        default_found,
        early_log,
    }
}

struct RefRow {
    name: String,
    oid: String,
    symref: String,
}

fn parse_ref_table(bytes: &[u8]) -> Vec<RefRow> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\0');
            Some(RefRow {
                name: fields.next()?.to_owned(),
                oid: fields.next()?.to_owned(),
                symref: fields.next()?.to_owned(),
            })
        })
        .collect()
}

fn find_ref<'a>(table: &'a [RefRow], target: &str) -> Option<&'a RefRow> {
    table.iter().find(|row| row.name == target)
}

/// How many of the last commits touched each file. On a branch, only its own commits.
pub(crate) fn recency_with_inputs(
    git: &dyn Git,
    root: &str,
    head_info: Option<(&str, &str)>,
    inputs: RecencyInputs,
) -> HashMap<Box<str>, u16> {
    let Some((head, branch)) = head_info else {
        return HashMap::new();
    };
    let default_bytes = inputs.default_found.unwrap_or_default();
    let default_table = parse_ref_table(&default_bytes);

    // `for-each-ref` skips a dangling `origin/HEAD`, so only fall back when absent.
    // Run `init.defaultBranch` in parallel on that path so repos without `origin/HEAD`
    // do not pay two serial spawns.
    let origin_head = find_ref(&default_table, "refs/remotes/origin/HEAD");
    let (remote, preloaded_configured) = if let Some(row) = origin_head {
        (
            row.symref
                .strip_prefix("refs/remotes/origin/")
                .map(str::to_owned),
            None,
        )
    } else {
        std::thread::scope(|scope| {
            let remote = scope.spawn(|| {
                output_str(
                    git,
                    root,
                    &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"],
                )
                .and_then(|name| name.strip_prefix("refs/remotes/origin/").map(str::to_owned))
            });
            let configured =
                scope.spawn(|| output_str(git, root, &["config", "--get", "init.defaultBranch"]));
            (
                remote.join().ok().flatten(),
                Some(configured.join().ok().flatten()),
            )
        })
    };

    let lookup_extra = |names: &[&str]| -> Vec<RefRow> {
        let extra: Vec<&str> = names
            .iter()
            .copied()
            .filter(|name| !matches!(*name, "main" | "master"))
            .collect();
        if extra.is_empty() {
            return Vec::new();
        }
        let refs: Vec<String> = extra
            .iter()
            .flat_map(|name| {
                [
                    format!("refs/remotes/origin/{name}"),
                    format!("refs/heads/{name}"),
                ]
            })
            .collect();
        let mut args = vec![
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(symref)",
        ];
        args.extend(refs.iter().map(String::as_str));
        output(git, root, &args).map_or_else(Vec::new, |bytes| parse_ref_table(&bytes))
    };

    let pick_base = |names: &[&str], extra_table: &[RefRow]| {
        let find = |target: &str| {
            find_ref(&default_table, target).or_else(|| find_ref(extra_table, target))
        };
        for name in names {
            let remote_ref = format!("refs/remotes/origin/{name}");
            if let Some(row) = find(&remote_ref) {
                return Some(((*name).to_owned(), remote_ref, row.oid.clone()));
            }
            let local_ref = format!("refs/heads/{name}");
            if let Some(row) = find(&local_ref) {
                return Some(((*name).to_owned(), local_ref, row.oid.clone()));
            }
        }
        None
    };

    // `origin/HEAD` strictly outranks `init.defaultBranch`: skip reading config when it resolves.
    let remote_extra = remote
        .as_deref()
        .map_or_else(Vec::new, |name| lookup_extra(&[name]));
    let remote_base = remote
        .as_deref()
        .and_then(|name| pick_base(&[name], &remote_extra));
    let (configured, extra_table, base) = if let Some(found) = remote_base {
        (None, remote_extra, Some(found))
    } else {
        let configured = preloaded_configured
            .unwrap_or_else(|| output_str(git, root, &["config", "--get", "init.defaultBranch"]));
        let mut names: Vec<&str> = Vec::with_capacity(4);
        for name in configured
            .iter()
            .map(String::as_str)
            .chain(["main", "master"])
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let extra = lookup_extra(&names);
        (configured, extra, None)
    };
    let base = base.or_else(|| {
        let mut names: Vec<&str> = Vec::with_capacity(4);
        for name in remote
            .iter()
            .chain(&configured)
            .map(String::as_str)
            .chain(["main", "master"])
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        pick_base(&names, &extra_table)
    });

    let hidden = base.and_then(|(name, base_ref, base_oid)| {
        if branch == name || base_oid == head {
            return None;
        }
        output_str(git, root, &["merge-base", "HEAD", &base_ref])
            .filter(|merge_base| merge_base != head)
    });
    let log_out = if hidden.is_none() {
        inputs.early_log.or_else(|| read_log(git, root, None))
    } else {
        read_log(git, root, hidden.as_deref())
    };
    log_out.map_or_else(HashMap::new, |out| parse_recency(&out))
}

/// How many of the last commits touched each file. On a branch, only its own commits.
pub(crate) fn recency(git: &dyn Git, root: &str) -> HashMap<Box<str>, u16> {
    let ((_, head_info), inputs) = std::thread::scope(|scope| {
        let head = scope.spawn(|| repository_and_head(git, root));
        let inputs = recency_inputs(git, root);
        (head.join().unwrap_or((None, None)), inputs)
    });
    let head_info = head_info
        .as_ref()
        .map(|(head, branch)| (head.as_str(), branch.as_str()));
    recency_with_inputs(git, root, head_info, inputs)
}
