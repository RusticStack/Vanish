//! What a review reads, as recorded.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers fail by panicking"
)]

mod case;
mod support;

use std::path::Path;

use case::{Case, answer, driver};
use serde_json::{Value, json};
use support::{Recording, commit_all, remove, run, try_run, write};
use tokio_util::sync::CancellationToken;
use vanish_git::DriverError;
use vanish_git::review::{
    BaseBranches, BranchCommitsInput, ComparisonBase, FileContentsInput, PreviewInput,
    ProtectedPaths, Reviewer,
};

/// What the status code resolves in these repositories: `main` for every other branch.
struct MainIsBase;

impl BaseBranches for MainIsBase {
    async fn comparison_base(
        &self,
        cwd: &Path,
        branch: &str,
        _: &CancellationToken,
    ) -> Result<Option<ComparisonBase>, DriverError> {
        let has_main = cwd.join(".git/refs/heads/main").exists();
        Ok((branch != "main" && has_main).then(|| ComparisonBase {
            base_ref: "main".to_owned(),
            comparison_ref: "refs/heads/main".to_owned(),
        }))
    }
}

/// A repository and a reviewer over it; requests only read.
struct Session<'a> {
    case: Case<'a>,
    reviewer: Reviewer<MainIsBase>,
}

impl<'a> Session<'a> {
    fn new(recording: &'a Recording, name: &str, setup: impl Fn(&Path)) -> Self {
        let case = Case::new(recording, name, setup);
        let driver = driver(&case.state);
        let reviewer = Reviewer::new(driver, MainIsBase, ProtectedPaths::default());
        Self { case, reviewer }
    }

    fn input<T: serde::de::DeserializeOwned>(&self, mut request: Value) -> T {
        request["cwd"] = json!(self.case.work());
        serde_json::from_value(request).unwrap()
    }

    /// Without the clock and the random token; returns the token.
    async fn preview(&mut self, context: &str, mut request: Value, token: Option<&Value>) -> Value {
        if let Some(token) = token {
            request["completionToken"] = token.clone();
        }
        let input: PreviewInput = self.input(request);
        let preview = self.reviewer.preview(&input, &CancellationToken::new());
        let mut preview = answer(preview.await);
        let mut token = Value::Null;
        if let Some(result) = preview.get_mut("ok").and_then(Value::as_object_mut) {
            assert!(result.remove("generatedAt").is_some(), "{context}");
            if let Some(found) = result.get_mut("completionToken") {
                token = std::mem::replace(found, json!("token"));
            }
        }
        self.case.answer(context, preview);
        token
    }

    async fn contents(&mut self, context: &str, request: Value) {
        let input: FileContentsInput = self.input(request);
        let contents = self
            .reviewer
            .file_contents(&input, &CancellationToken::new())
            .await;
        self.case.answer(context, answer(contents));
    }

    async fn commits(&mut self, context: &str, request: Value) {
        let input: BranchCommitsInput = self.input(request);
        let commits = self
            .reviewer
            .branch_commits(&input, &CancellationToken::new())
            .await;
        self.case.answer(context, answer(commits));
    }

    /// Reading changed nothing that is not recorded.
    fn finish(mut self) {
        self.case.state("afterwards");
    }
}

/// A topic branch with commits, staged and unstaged edits, renames, deletions and new files.
fn worked_on(root: &Path) {
    let work = root.join("work");
    let numbered: String = (1..=40).map(|n| format!("line {n}\n")).collect();
    support::init(
        &work,
        &[
            ("a.txt", "one\ntwo\nthree\n"),
            ("long.txt", &numbered),
            ("moved.txt", "stays the same\nacross a move\n"),
            ("gone.txt", "going\n"),
            ("dir/with space.txt", "spaced\n"),
            ("script.sh", "echo hi\n"),
            (".gitignore", "*.log\n"),
        ],
    );
    run(&work, &["config", "user.name", "A"]);
    run(&work, &["config", "user.email", "a@example.com"]);
    run(&work, &["checkout", "-q", "-b", "topic"]);
    write(&work, "a.txt", "one\ncommitted\nthree\n");
    run(&work, &["mv", "moved.txt", "dir/moved here.txt"]);
    write(&work, "image.png", b"\x89PNG\0\x01\x02");
    commit_all(&work, "topic: first");
    run(&work, &["update-index", "--chmod=+x", "script.sh"]);
    run(&work, &["commit", "-q", "-m", "make it executable"]);
    write(
        &work,
        "long.txt",
        numbered.replace("line 7\n", "line seven\n"),
    );
    write(&work, "dir/with space.txt", "spaced   \n");
    run(&work, &["add", "long.txt"]);
    write(
        &work,
        "long.txt",
        numbered
            .replace("line 7\n", "line seven\n")
            .replace("line 30\n", "line thirty\n"),
    );
    remove(&work, "gone.txt");
    write(&work, "new file.txt", "brand new\n");
    write(&work, "data.bin", b"\0\x01\x02\x03");
    write(&work, "uni-çødé.txt", "naïve\n");
    write(&work, "noise.log", "ignored\n");
}

fn selector(path: &str, previous: Option<&str>, kind: &str, change: &str) -> Value {
    json!({ "path": path, "previousPath": previous, "sourceKind": kind, "changeType": change })
}

#[tokio::test]
async fn previews_as_recorded() {
    let recording = &Recording::open("review_previews");
    let mut session = Session::new(recording, "previews", worked_on);
    for (name, request) in [
        ("plain", json!({})),
        ("fingerprints", json!({ "includeFileFingerprints": true })),
        ("ignoring whitespace", json!({ "ignoreWhitespace": true })),
        ("metadata only", json!({ "metadataOnly": true })),
        ("working tree only", json!({ "sourceKind": "working-tree" })),
        ("branch only", json!({ "sourceKind": "branch-range" })),
        ("explicit base", json!({ "baseRef": "main" })),
        ("base that is not there", json!({ "baseRef": "nowhere" })),
        ("tracked only", json!({ "trackedOnly": true })),
    ] {
        session.preview(name, request, None).await;
    }

    for (name, extra) in [
        ("completion", json!({})),
        ("completion delta", json!({ "completionDelta": true })),
        (
            "completion delta of metadata",
            json!({ "completionDelta": true, "metadataOnly": true }),
        ),
        (
            "completion delta with fingerprints",
            json!({ "completionDelta": true, "metadataOnly": true, "includeFileFingerprints": true }),
        ),
    ] {
        let mut first = extra.clone();
        first["trackedOnly"] = json!(true);
        first.as_object_mut().unwrap().remove("completionDelta");
        let token = session
            .preview(&format!("{name}: tracked"), first, None)
            .await;
        session.preview(name, extra, Some(&token)).await;
    }

    let files = [
        ("a.txt", None, "branch-range", "change"),
        ("long.txt", None, "working-tree", "change"),
        ("gone.txt", None, "working-tree", "deleted"),
        ("new file.txt", None, "working-tree", "new"),
        ("new file.txt", None, "branch-range", "new"),
        ("data.bin", None, "working-tree", "new"),
        ("uni-çødé.txt", None, "working-tree", "new"),
        ("image.png", None, "branch-range", "new"),
        ("script.sh", None, "branch-range", "change"),
        ("dir/with space.txt", None, "working-tree", "change"),
        (
            "dir/moved here.txt",
            Some("moved.txt"),
            "branch-range",
            "rename-pure",
        ),
    ];
    for (path, previous, kind, change) in files {
        for fingerprints in [false, true] {
            let request = json!({
                "file": selector(path, previous, kind, change),
                "includeFileFingerprints": fingerprints,
            });
            session
                .preview(
                    &format!("file {path} {kind} {fingerprints}"),
                    request,
                    None,
                )
                .await;
        }
    }
    session
        .preview(
            "selectors that disagree",
            json!({ "sourceKind": "branch-range", "file": selector("a.txt", None, "working-tree", "change") }),
            None,
        )
        .await;
    for kind in ["working-tree", "branch-range"] {
        let group: Vec<Value> = files
            .iter()
            .filter(|file| file.2 == kind)
            .map(|(path, previous, kind, change)| selector(path, *previous, kind, change))
            .collect();
        for fingerprints in [false, true] {
            session
                .preview(
                    &format!("group {kind} {fingerprints}"),
                    json!({ "files": group, "includeFileFingerprints": fingerprints }),
                    None,
                )
                .await;
        }
    }
    session.finish();
}

#[tokio::test]
async fn commits_as_recorded() {
    let recording = &Recording::open("review_commits");
    let mut session = Session::new(recording, "commits", worked_on);
    let work = session.case.work();
    let revision = |name: &str| run(&work, &["rev-parse", name]).trim().to_owned();
    let (head, first, root) = (revision("HEAD"), revision("HEAD~1"), revision("main"));
    for (name, sha) in [("mode change", &head), ("renames", &first), ("root", &root)] {
        for fingerprints in [false, true] {
            let request = json!({ "commitSha": sha, "includeFileFingerprints": fingerprints });
            session.preview(name, request, None).await;
        }
    }
    session
        .preview(
            "metadata",
            json!({ "commitSha": first, "metadataOnly": true }),
            None,
        )
        .await;
    session
        .preview(
            "one file of a commit",
            json!({
                "commitSha": first,
                "includeFileFingerprints": true,
                "file": selector("dir/moved here.txt", Some("moved.txt"), "commit", "rename-pure"),
            }),
            None,
        )
        .await;
    session
        .preview(
            "files of a commit",
            json!({
                "commitSha": first,
                "files": [
                    selector("a.txt", None, "commit", "change"),
                    selector("image.png", None, "commit", "new"),
                ],
            }),
            None,
        )
        .await;
    for (name, request) in [
        ("not an id", json!({ "commitSha": "HEAD" })),
        ("unknown id", json!({ "commitSha": "1".repeat(40) })),
        (
            "source that is not a commit",
            json!({ "commitSha": head, "file": selector("a.txt", None, "working-tree", "change") }),
        ),
        (
            "commit file without id",
            json!({ "file": selector("a.txt", None, "commit", "change") }),
        ),
    ] {
        session.preview(name, request, None).await;
    }
    for (name, request) in [
        ("since main", json!({})),
        ("since a named base", json!({ "baseRef": "main" })),
    ] {
        session.commits(name, request).await;
    }
    for (name, sha, parent, change, old, new) in [
        (
            "commit rename",
            &first,
            &root,
            "rename-pure",
            "moved.txt",
            "dir/moved here.txt",
        ),
        (
            "commit binary",
            &first,
            &root,
            "new",
            "image.png",
            "image.png",
        ),
        ("commit moved on", &first, &head, "change", "a.txt", "a.txt"),
    ] {
        let request = json!({
            "sourceKind": "commit", "changeType": change, "baseRef": parent, "headRef": sha,
            "oldPath": old, "newPath": new,
        });
        session.contents(name, request).await;
    }
    for (name, kind, change, path) in [
        ("working tree", "working-tree", "change", "long.txt"),
        ("working tree new", "working-tree", "new", "new file.txt"),
        (
            "working tree deleted",
            "working-tree",
            "deleted",
            "gone.txt",
        ),
        ("working tree binary", "working-tree", "new", "data.bin"),
        ("working tree missing", "working-tree", "new", "missing.txt"),
        (
            "working tree outside",
            "working-tree",
            "new",
            "../../outside.txt",
        ),
        ("working tree directory", "working-tree", "new", "dir"),
        ("branch range", "branch-range", "change", "a.txt"),
    ] {
        let request = json!({
            "sourceKind": kind, "changeType": change,
            "baseRef": if kind == "branch-range" { "main" } else { "HEAD" },
            "headRef": if kind == "branch-range" { Some("topic") } else { None },
            "oldPath": path, "newPath": path,
        });
        session.contents(name, request).await;
    }
    session.finish();
}

/// Output limits, legacy encodings, line-ending conversion and attributes.
fn awkward(root: &Path) {
    let work = root.join("work");
    support::init(
        &work,
        &[
            ("crlf.txt", "a\nb\n"),
            ("ident.txt", "$Id$\nbody\n"),
            (".gitattributes", "*.crlf text eol=crlf\nident.txt ident\n"),
        ],
    );
    run(&work, &["config", "user.name", "A"]);
    run(&work, &["config", "user.email", "a@example.com"]);
    run(&work, &["config", "core.autocrlf", "true"]);
    remove(&work, "ident.txt");
    run(&work, &["checkout", "-q", "--", "ident.txt"]);
    write(&work, "crlf.txt", "a\r\nchanged\r\n");
    write(&work, "other.crlf", "x\r\ny\r\n");
    // Chinese in GB18030 and Korean in EUC-KR.
    write(
        &work,
        "gb.txt",
        b"\xd5\xe2\xca\xc7\xd2\xbb\xb8\xf6\xd6\xd0\xce\xc4\xce\xc4\xbc\xfe\xa3\xac\xce\xd2\xc3\xc7\xb5\xc4\xc4\xda\xc8\xdd\n",
    );
    write(
        &work,
        "kr.txt",
        b"\xc0\xcc\xb0\xcd\xc0\xba \xc7\xd1\xb1\xdb \xb9\xae\xbc\xad\xc0\xd4\xb4\xcf\xb4\xd9\n",
    );
    write(&work, "latin1.txt", b"caf\xe9 na\xefve\n");
    for name in ["big-1.txt", "big-2.txt", "big-3.txt"] {
        let big: String = (0..3500).map(|n| format!("{name} line {n}\n")).collect();
        write(&work, name, big);
    }
}

#[tokio::test]
async fn limits_encodings_and_conversions_as_recorded() {
    let recording = &Recording::open("review_limits");
    let mut session = Session::new(recording, "awkward", awkward);
    for (name, request) in [
        ("truncated", json!({})),
        (
            "truncated with fingerprints",
            json!({ "includeFileFingerprints": true }),
        ),
        (
            "metadata",
            json!({ "metadataOnly": true, "includeFileFingerprints": true }),
        ),
    ] {
        session.preview(name, request, None).await;
    }
    let file = |path: &str, change: &str| selector(path, None, "working-tree", change);
    for (path, change) in [
        ("crlf.txt", "change"),
        ("other.crlf", "new"),
        ("gb.txt", "new"),
        ("kr.txt", "new"),
        ("latin1.txt", "new"),
        ("big-2.txt", "new"),
    ] {
        let request = json!({ "file": file(path, change), "includeFileFingerprints": true });
        session.preview(path, request, None).await;
        let contents = json!({
            "sourceKind": "working-tree", "changeType": change, "baseRef": "HEAD", "headRef": null,
            "oldPath": path, "newPath": path,
        });
        session
            .contents(&format!("contents {path}"), contents)
            .await;
    }
    session
        .contents(
            "ident collapses",
            json!({
                "sourceKind": "working-tree", "changeType": "change", "baseRef": "HEAD",
                "headRef": null, "oldPath": "ident.txt", "newPath": "ident.txt",
            }),
        )
        .await;
    session
        .preview(
            "a group past the limit",
            json!({ "files": [
                file("big-1.txt", "new"), file("big-2.txt", "new"), file("big-3.txt", "new"),
            ] }),
            None,
        )
        .await;
    session.finish();
}

#[tokio::test]
async fn places_without_history_as_recorded() {
    let recording = &Recording::open("review_without_history");

    let mut unborn = Session::new(recording, "unborn", |root| {
        let work = root.join("work");
        support::init(&work, &[]);
        write(&work, "first.txt", "hello\n");
        write(&work, "staged.txt", "staged\n");
        run(&work, &["add", "staged.txt"]);
    });
    for (name, request) in [
        ("unborn", json!({})),
        ("unborn tracked", json!({ "trackedOnly": true })),
        (
            "unborn file",
            json!({ "file": selector("staged.txt", None, "working-tree", "new") }),
        ),
    ] {
        unborn.preview(name, request, None).await;
    }
    unborn.commits("unborn commits", json!({})).await;
    unborn.finish();

    let mut plain = Session::new(recording, "plain directory", |root| write(&root.join("work"), "file.txt", "no repository\n"));
    plain
        .preview("not a repository", json!({}), None)
        .await;
    plain.commits("no commits", json!({})).await;
    plain.finish();

    let mut conflicted = Session::new(recording, "conflict", |root| {
        let work = root.join("work");
        support::init(&work, &[("a.txt", "base\n")]);
        run(&work, &["checkout", "-q", "-b", "side"]);
        write(&work, "a.txt", "side\n");
        commit_all(&work, "side");
        run(&work, &["checkout", "-q", "main"]);
        write(&work, "a.txt", "main\n");
        commit_all(&work, "main");
        assert!(!try_run(&work, &["merge", "side"]).0);
    });
    conflicted
        .preview("during a conflict", json!({}), None)
        .await;
    conflicted.finish();
}

#[tokio::test]
async fn a_long_branch_is_cut_at_a_hundred_commits() {
    let recording = &Recording::open("review_long_branch");
    let mut session = Session::new(recording, "long branch", |root| {
        let work = root.join("work");
        support::init(&work, &[("a.txt", "base\n")]);
        run(&work, &["checkout", "-q", "-b", "long"]);
        for n in 0..102 {
            let subject = format!("commit {n} {}", "é".repeat(if n == 101 { 400 } else { 0 }));
            run(&work, &["commit", "-q", "--allow-empty", "-m", &subject]);
        }
    });
    session.commits("long branch", json!({})).await;
    session.finish();
}
