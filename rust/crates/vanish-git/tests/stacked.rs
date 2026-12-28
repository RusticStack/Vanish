//! The commit and push steps of a stacked action, as recorded: results, progress events, what text
//! generation is asked and the repositories left behind.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers fail by panicking"
)]

mod case;
mod support;

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use case::{Case, driver, git, push_state, tag};
use serde_json::{Value, json};
use support::{Recording, commit_all, remove, run, write, write_hook};
use tokio_util::sync::CancellationToken;
use vanish_git::branch_name::unused_feature_branch_name;
use vanish_git::branches::CreateRefInput;
use vanish_git::lfs::{for_panel, upload_endpoint};
use vanish_git::push::PushState;
use vanish_git::stacked::{
    ActionEvent, CheckoutStatus, CommitMessageRequest, Event, GeneratedCommitMessage, StackedError,
    StackedHost, StackedInput, run_stacked_action,
};
use vanish_git::status::{LocalOptions, Status};
use vanish_git::{DriverPaths, GitCommandError, GitDriver, GitFailureReason};

/// What other parts of the server provide.
struct Host {
    status: Status,
    driver: GitDriver,
    generated: Value,
    requests: Mutex<Vec<Value>>,
}

fn failed(error: GitCommandError) -> StackedError {
    StackedError::Driver(error.into())
}

impl StackedHost for Host {
    async fn status(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<CheckoutStatus, StackedError> {
        let options = LocalOptions {
            without_numstat: true,
            ..LocalOptions::default()
        };
        let details = self.status.local_details(cwd, &options, cancel).await;
        let details = details.map_err(failed)?;
        Ok(CheckoutStatus {
            branch: details.branch,
        })
    }

    async fn push_state(
        &self,
        cwd: &Path,
        _: &CancellationToken,
    ) -> Result<PushState, StackedError> {
        push_state(&self.status, cwd).await.map_err(failed)
    }

    async fn generate_commit_message(
        &self,
        request: CommitMessageRequest<'_>,
        _: &CancellationToken,
    ) -> Result<GeneratedCommitMessage, StackedError> {
        self.requests.lock().unwrap().push(json!({
            "branch": request.branch,
            "stagedSummary": request.staged_summary,
            "stagedPatch": request.staged_patch,
            "includeBranch": request.include_branch,
        }));
        let text = |key: &str| self.generated[key].as_str().map(str::to_owned);
        Ok(GeneratedCommitMessage {
            subject: text("subject").unwrap_or_default(),
            body: text("body").unwrap_or_default(),
            branch: text("branch"),
            conventional_commits: false,
        })
    }

    async fn local_branch_names(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, StackedError> {
        Ok(self.driver.list_local_branch_names(cwd, cancel).await?)
    }

    async fn create_and_switch(
        &self,
        cwd: &Path,
        branch: &str,
        start_point: &str,
        cancel: &CancellationToken,
    ) -> Result<(), StackedError> {
        let input = CreateRefInput {
            cwd: cwd.to_owned(),
            ref_name: branch.to_owned(),
            switch_ref: true,
            start_point: Some(start_point.to_owned()),
        };
        self.driver.create_ref(&input, cancel).await?;
        Ok(())
    }
}

/// Git's output and the trace of its hooks arrive on their own schedules, so output lines and
/// hook starts and ends are compared as two sequences. Hook timings differ from run to run.
fn settled(mut outcome: Value) -> Value {
    let Some(Value::Array(events)) = outcome.get_mut("events").map(Value::take) else {
        return outcome;
    };
    let (mut lines, mut hooks, mut steps) = (Vec::new(), Vec::new(), Vec::new());
    for mut event in events {
        if let Some(duration) = event.get_mut("durationMs")
            && duration.is_number()
        {
            *duration = json!("some");
        }
        match event["kind"].as_str() {
            Some("hook_output") => {
                // The hook test asserts the names.
                event.as_object_mut().unwrap().remove("hookName");
                lines.push(event);
            }
            Some("hook_started" | "hook_finished") => hooks.push(event),
            _ => steps.push(event),
        }
    }
    outcome["events"] = json!(steps);
    outcome["lines"] = json!(lines);
    outcome["hooks"] = json!(hooks);
    outcome
}

fn action_host(state: &Path) -> Host {
    let paths = DriverPaths {
        worktrees_dir: state.join("worktrees"),
        home_dir: state.join("home"),
    };
    Host {
        status: Status::new(git(), Box::new(|| Duration::from_secs(30))),
        driver: GitDriver::new(git(), paths),
        generated: json!({
            "subject": "Add the thing.",
            "body": "\n  Because it was missing.  \n",
            "branch": "feature/add-the-thing",
        }),
        requests: Mutex::default(),
    }
}

/// Returns the events the action reported.
async fn act(recording: &Recording, name: &str, scenario: &Scenario) -> Vec<ActionEvent> {
    let mut case = Case::new(recording, name, scenario.setup);
    let mut request = scenario.input.clone();
    request["cwd"] = json!(case.work());
    request["actionId"] = json!("action-1");
    let input: StackedInput = serde_json::from_value(request).unwrap();
    let host = action_host(&case.state);
    let events = Mutex::new(Vec::<ActionEvent>::new());
    let record = |event: &ActionEvent| events.lock().unwrap().push(event.clone());
    let result = run_stacked_action(
        &driver(),
        &host,
        &input,
        Some(&record),
        &CancellationToken::new(),
    )
    .await;
    host.status.shutdown();
    let reported = events.into_inner().unwrap();
    let mut outcome = json!({
        "events": reported,
        "requests": *host.requests.lock().unwrap(),
    });
    match result {
        Ok(result) => outcome["result"] = serde_json::to_value(result).unwrap(),
        Err(error) => {
            let tag = match &error {
                StackedError::Manager { .. } => "GitManagerError",
                StackedError::Driver(error) => tag(error),
                _ => "Host",
            };
            outcome["error"] = json!({ "tag": tag, "message": error.to_string() });
        }
    }
    // The recorded toast offers a next action, which no client shows.
    case.answer_without("outcome", settled(outcome), &["cta"]);
    case.state("outcome");
    reported
}

struct Scenario {
    setup: fn(&Path),
    input: Value,
}

/// A repository on `main`, published to a bare `origin`.
fn published(root: &Path) {
    let work = root.join("work");
    support::init(&work, &[("a.txt", "one\n"), ("b.txt", "two\n")]);
    run(&work, &["config", "user.name", "A"]);
    run(&work, &["config", "user.email", "a@example.com"]);
    let remote = root.join("remote.git");
    std::fs::create_dir_all(&remote).unwrap();
    run(&remote, &["init", "-q", "--bare", "-b", "main"]);
    run(&work, &["remote", "add", "origin", "../remote.git"]);
    run(
        &work,
        &["config", "remote.origin.followRemoteHEAD", "never"],
    );
    run(&work, &["push", "-q", "-u", "origin", "main"]);
}

fn edited(root: &Path) {
    published(root);
    let work = root.join("work");
    write(&work, "a.txt", "changed\n");
    remove(&work, "b.txt");
    write(&work, "c.txt", "new\n");
}

fn ahead(root: &Path) {
    edited(root);
    commit_all(&root.join("work"), "local work");
}

fn topic(root: &Path) {
    published(root);
    let work = root.join("work");
    run(&work, &["checkout", "-q", "-b", "topic"]);
    write(&work, "a.txt", "on topic\n");
}

#[tokio::test]
async fn a_topic_tracks_upstream_but_reviews_its_origin_lfs_upload_before_committing() {
    let directory = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(directory.path()).unwrap();
    published(&root);
    let work = root.join("work");
    run(&root, &["clone", "-q", "--bare", "remote.git", "base.git"]);
    run(&work, &["remote", "add", "upstream", "../base.git"]);
    run(&work, &["fetch", "-q", "upstream"]);
    run(
        &work,
        &["branch", "--set-upstream-to=upstream/main", "main"],
    );
    let address = "https://uploads.example.invalid/files";
    run(&work, &["config", "remote.origin.lfspushurl", address]);
    let cancel = CancellationToken::new();
    let git = git();
    // main publishes to its own upstream. A topic based on the same ref publishes to origin.
    assert!(
        upload_endpoint(&git, &work, &cancel)
            .await
            .unwrap()
            .is_none()
    );
    run(
        &work,
        &["checkout", "-q", "-b", "topic", "--track", "upstream/main"],
    );
    write(&work, "a.txt", "topic changes\n");
    hook(
        &root,
        "pre-push",
        "echo \"$1\" > hook-remote\ngit config --get lfs.pushurl > hook-address",
    );
    let host = action_host(&root.join("state"));
    let mut input: StackedInput = serde_json::from_value(json!({
        "cwd": work, "actionId": "publish", "action": "commit_push",
        "commitMessage": "Publish topic", "expectedBranch": "topic"
    }))
    .unwrap();
    let head = || run(&work, &["rev-parse", "HEAD"]);
    let before = head();
    let config = std::fs::read(work.join(".git/config")).unwrap();
    let refused = run_stacked_action(&driver(), &host, &input, None, &cancel).await;
    assert!(matches!(refused, Err(StackedError::Driver(error))
        if error.command_error().unwrap().reason == Some(GitFailureReason::LfsConfirmationRequired)));
    assert_eq!(head(), before);
    assert_eq!(std::fs::read(work.join(".git/config")).unwrap(), config);
    assert!(!work.join("hook-remote").exists());

    let review = upload_endpoint(&git, &work, &cancel)
        .await
        .unwrap()
        .unwrap();
    let panel = for_panel(&git, &work, &cancel).await.unwrap();
    assert_eq!(
        panel.large_files.unwrap().unwrap().upload.as_ref(),
        Some(&review)
    );
    assert_eq!(review.address, address);
    input.lfs_confirmation = Some(review.confirmation.unwrap());
    run_stacked_action(&driver(), &host, &input, None, &cancel)
        .await
        .unwrap();
    host.status.shutdown();
    assert_eq!(
        std::fs::read_to_string(work.join("hook-remote"))
            .unwrap()
            .trim(),
        "origin"
    );
    assert_eq!(
        std::fs::read_to_string(work.join("hook-address"))
            .unwrap()
            .trim(),
        address
    );
    assert_eq!(
        run(&root.join("remote.git"), &["rev-parse", "refs/heads/topic"]),
        head()
    );
}

fn taken_names(root: &Path) {
    edited(root);
    let work = root.join("work");
    run(&work, &["branch", "feature/add-the-thing"]);
    run(&work, &["branch", "feature/add-the-thing-2/nested"]);
}

fn hook(root: &Path, name: &str, script: &str) {
    write_hook(
        root,
        &format!("work/.git/hooks/{name}"),
        format!("#!/bin/sh\n{script}\n"),
    );
}

fn talking_hook(root: &Path) {
    edited(root);
    hook(
        root,
        "pre-commit",
        "printf '\\033[32mchecking\\033[0m\\n'\nprintf '   \\n'\nprintf '%0600d\\n' 1\necho warned >&2\nsleep 3",
    );
    hook(root, "commit-msg", "exit 0");
}

fn failing_hook(root: &Path) {
    edited(root);
    hook(root, "pre-commit", "echo nope >&2\nsleep 3\nexit 1");
}

fn rejecting_remote(root: &Path) {
    ahead(root);
    write_hook(
        root,
        "remote.git/hooks/pre-receive",
        "#!/bin/sh\necho denied\nexit 1\n",
    );
}

fn unborn(root: &Path) {
    let work = root.join("work");
    support::init(&work, &[]);
    run(&work, &["config", "user.name", "A"]);
    run(&work, &["config", "user.email", "a@example.com"]);
    write(&work, "first.txt", "hello\n");
}

fn detached(root: &Path) {
    edited(root);
    run(&root.join("work"), &["checkout", "-q", "--detach"]);
}

/// A name, the repository it starts from and the request.
type Named = (&'static str, fn(&Path), Value);

async fn act_all(recording: &str, scenarios: Vec<Named>) -> Vec<ActionEvent> {
    let recording = Recording::open(recording);
    let mut reported = Vec::new();
    for (name, setup, input) in scenarios {
        reported.extend(act(&recording, name, &Scenario { setup, input }).await);
    }
    reported
}

#[test]
fn feature_branch_names_as_recorded() {
    let recording = Recording::open("feature_branch_names");
    let mut names = recording.scenario("names");
    let long = "word ".repeat(30);
    let subjects = [
        "Add the thing.",
        "  Fix: `quoted` 'names' \"here\"  ",
        "Très café Ærø Łódź ﬁ ǅ İ ß Ⅷ ½",
        "日本語のみ",
        "",
        "   ",
        "---///___",
        "a//b--c__d",
        "/leading/and/trailing/",
        "user/name: thing",
        "feature/add-the-thing",
        "Feature/Add-The-Thing",
        "release/v1.2.3",
        "ends.with.dots...",
        "\u{feff}bom\u{a0}space\u{85}next",
        &long,
        &"x".repeat(80),
        &format!("{}-tail", "y".repeat(63)),
        "σΣς MIXED Case",
    ];
    let existing = [
        "main",
        "feature/add-the-thing",
        "Feature/Add-The-Thing-2",
        "feature/add-the-thing-3/nested",
        "release",
        "release-2",
        "user/name-thing/deeper",
        "user-2",
        "feature/update",
    ];
    for subject in subjects {
        for existing in [&existing[..], &[], &["feature"]] {
            let name = unused_feature_branch_name(existing.iter().copied(), subject);
            names.answer(
                &format!("{subject:?} beside {}", existing.len()),
                &json!(name),
            );
        }
    }
}

#[tokio::test]
async fn commits_as_recorded() {
    let long = format!("Subject {}\r\n\r\nBody line\r\n", "x".repeat(90));
    act_all(
        "stacked_commits",
        vec![
            (
                "typed commit",
                edited,
                json!({ "action": "commit", "commitMessage": long }),
            ),
            ("generated commit", edited, json!({ "action": "commit" })),
            (
                "selected files",
                edited,
                json!({ "action": "commit", "filePaths": ["a.txt", "c.txt"] }),
            ),
            (
                "nothing to commit",
                published,
                json!({ "action": "commit" }),
            ),
            (
                "nothing to commit, typed",
                published,
                json!({ "action": "commit", "commitMessage": "x" }),
            ),
            ("commit detached", detached, json!({ "action": "commit" })),
            (
                "the branch moved",
                edited,
                json!({ "action": "commit", "expectedBranch": "other" }),
            ),
        ],
    )
    .await;
}

#[tokio::test]
async fn pushes_as_recorded() {
    act_all(
        "stacked_pushes",
        vec![
            (
                "commit and push",
                edited,
                json!({ "action": "commit_push" }),
            ),
            (
                "commit and push a topic",
                topic,
                json!({ "action": "commit_push" }),
            ),
            ("push", ahead, json!({ "action": "push" })),
            ("push up to date", published, json!({ "action": "push" })),
            (
                "push detached",
                detached,
                json!({ "action": "commit_push" }),
            ),
            (
                "the expected branch",
                edited,
                json!({ "action": "commit_push", "expectedBranch": "main" }),
            ),
            (
                "rejected push",
                rejecting_remote,
                json!({ "action": "push" }),
            ),
        ],
    )
    .await;
}

#[tokio::test]
async fn feature_branches_as_recorded() {
    act_all("stacked_feature_branches", vec![
        (
            "feature branch",
            edited,
            json!({ "action": "commit_push", "featureBranch": true }),
        ),
        (
            "feature branch with a typed message",
            edited,
            json!({ "action": "commit", "featureBranch": true, "commitMessage": "Très café: ø!" }),
        ),
        (
            "feature branch next to taken names",
            taken_names,
            json!({ "action": "commit", "featureBranch": true }),
        ),
        (
            "feature branch without changes",
            published,
            json!({ "action": "commit", "featureBranch": true }),
        ),
        (
            "feature branch before the first commit",
            unborn,
            json!({ "action": "commit", "featureBranch": true }),
        ),
        (
            "feature branch from a detached head",
            detached,
            json!({ "action": "commit", "featureBranch": true }),
        ),
        (
            "feature branch only to push",
            edited,
            json!({ "action": "push", "featureBranch": true }),
        ),
    ])
    .await;
}

#[tokio::test]
async fn hooks_as_recorded() {
    let reported = act_all(
        "stacked_hooks",
        vec![
            ("hook output", talking_hook, json!({ "action": "commit" })),
            ("hook failure", failing_hook, json!({ "action": "commit" })),
            (
                "hook failure on a new branch",
                failing_hook,
                json!({ "action": "commit", "featureBranch": true }),
            ),
        ],
    )
    .await;
    // Git runs hooks with their output on stderr, so every such line belongs to `pre-commit`.
    for event in &reported {
        if let Event::HookOutput {
            hook_name, stream, ..
        } = &event.event
            && *stream == "stderr"
        {
            assert_eq!(hook_name.as_deref(), Some("pre-commit"), "{event:?}");
        }
    }
}
