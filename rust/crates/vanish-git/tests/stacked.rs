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

use case::{Case, driver, git, push_state};
use serde_json::{Value, json};
use support::{Recording, commit_all, remove, run, write};
use tokio_util::sync::CancellationToken;
use vanish_git::branch_name::unused_feature_branch_name;
use vanish_git::branches::CreateRefInput;
use vanish_git::push::PushState;
use vanish_git::stacked::{
    ActionEvent, CheckoutStatus, CommitMessageRequest, Event, FinalCheckout,
    GeneratedCommitMessage, PrStep, PullRequestRequest, StackedError, StackedHost, StackedInput,
    run_stacked_action,
};
use vanish_git::status::{LocalOptions, RemoteOptions, Status};
use vanish_git::{DriverError, DriverPaths, GitCommandError, GitDriver};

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
            has_upstream: details.has_upstream,
            ahead_count: details.ahead_count,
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

    async fn open_pull_request(
        &self,
        _: PullRequestRequest<'_>,
        _: &(dyn Fn(Event) + Send + Sync),
        _: &CancellationToken,
    ) -> Result<PrStep, StackedError> {
        Err(StackedError::Driver(DriverError::Cancelled))
    }

    async fn final_checkout(&self, cwd: &Path) -> Option<FinalCheckout> {
        let options = RemoteOptions {
            await_fetch: true,
            ..RemoteOptions::default()
        };
        let cancel = CancellationToken::new();
        let details = self.status.remote_details(cwd, &options, &cancel).await;
        let details = details.ok()?;
        details.branch.as_ref()?;
        Some(FinalCheckout {
            is_default_branch: details.is_default_branch,
            has_upstream: details.has_upstream,
        })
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

/// Returns the events the action reported.
async fn act(recording: &Recording, name: &str, scenario: &Scenario) -> Vec<ActionEvent> {
    let mut case = Case::new(recording, name, scenario.setup);
    let mut request = scenario.input.clone();
    request["cwd"] = json!(case.work());
    request["actionId"] = json!("action-1");
    let input: StackedInput = serde_json::from_value(request).unwrap();
    let paths = DriverPaths {
        worktrees_dir: case.state.join("worktrees"),
        home_dir: case.state.join("home"),
    };
    let host = Host {
        status: Status::new(git(), Box::new(|| Duration::from_secs(30))),
        driver: GitDriver::new(git(), paths),
        generated: json!({
            "subject": "Add the thing.",
            "body": "\n  Because it was missing.  \n",
            "branch": "feature/add-the-thing",
        }),
        requests: Mutex::default(),
    };
    let events = Mutex::new(Vec::<ActionEvent>::new());
    let record = |event: &ActionEvent| events.lock().unwrap().push(event.clone());
    let result = run_stacked_action(
        &driver(&case.state),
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
                StackedError::Driver(error) => error.tag(),
                _ => "Host",
            };
            outcome["error"] = json!({ "tag": tag, "message": error.to_string() });
        }
    }
    case.check("outcome", settled(outcome));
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

fn taken_names(root: &Path) {
    edited(root);
    let work = root.join("work");
    run(&work, &["branch", "feature/add-the-thing"]);
    run(&work, &["branch", "feature/add-the-thing-2/nested"]);
}

fn hook(root: &Path, name: &str, script: &str) {
    let path = root.join("work/.git/hooks").join(name);
    write(
        path.parent().unwrap(),
        name,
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
    let path = root.join("remote.git/hooks");
    write(&path, "pre-receive", "#!/bin/sh\necho denied\nexit 1\n");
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
