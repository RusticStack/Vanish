//! The commit and push steps of a stacked action against the TypeScript `GitManager`: results,
//! progress events, what text generation is asked and the repositories left behind.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers fail by panicking"
)]

mod pair;
mod support;

use std::path::Path;
use std::sync::{Arc, Mutex};

use pair::{Pair, compare, cwd_text, driver, normalized, without_nulls};
use serde_json::{Value, json};
use support::{Oracle, commit_all, remove, run, write};
use tokio_util::sync::CancellationToken;
use vanish_git::DriverError;
use vanish_git::branch_name::unused_feature_branch_name;
use vanish_git::push::PushState;
use vanish_git::stacked::{
    ActionEvent, CheckoutStatus, CommitMessageRequest, Event, FinalCheckout,
    GeneratedCommitMessage, PrStep, PullRequestRequest, StackedError, StackedHost, StackedInput,
    run_stacked_action,
};

/// What other parts of the server provide, answered by their TypeScript originals, which run on
/// the Rust side's repository.
struct Host {
    oracle: Arc<Mutex<Oracle>>,
    generated: Value,
    requests: Mutex<Vec<Value>>,
}

impl Host {
    fn ask(&self, op: &str, input: Value) -> Result<Value, StackedError> {
        let mut answer = self.oracle.lock().unwrap().call(op, input);
        match answer.get_mut("ok") {
            Some(ok) => Ok(ok.take()),
            None => Err(StackedError::Host(
                answer["error"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
            )),
        }
    }

    fn state(&self, cwd: &Path) -> Result<Value, StackedError> {
        self.ask("pushState", json!({ "cwd": cwd_text(cwd) }))
    }
}

impl StackedHost for Host {
    async fn status(
        &self,
        cwd: &Path,
        _: &CancellationToken,
    ) -> Result<CheckoutStatus, StackedError> {
        let status = self.ask("status", json!({ "cwd": cwd_text(cwd) }))?;
        Ok(CheckoutStatus {
            branch: status["branch"].as_str().map(str::to_owned),
            has_upstream: status["hasUpstream"].as_bool().unwrap(),
            ahead_count: status["aheadCount"].as_u64().unwrap(),
        })
    }

    async fn push_state(
        &self,
        cwd: &Path,
        _: &CancellationToken,
    ) -> Result<PushState, StackedError> {
        Ok(serde_json::from_value(self.state(cwd)?).unwrap())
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
        _: &CancellationToken,
    ) -> Result<Vec<String>, StackedError> {
        let names = self.ask("localBranchNames", json!({ "cwd": cwd_text(cwd) }))?;
        Ok(serde_json::from_value(names).unwrap())
    }

    async fn create_and_switch(
        &self,
        cwd: &Path,
        branch: &str,
        start_point: &str,
        _: &CancellationToken,
    ) -> Result<(), StackedError> {
        let input = json!({ "cwd": cwd_text(cwd), "branch": branch, "startPoint": start_point });
        self.ask("createAndSwitch", input).map(drop)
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
        let status = self.state(cwd).ok()?;
        status["branch"].as_str()?;
        Some(FinalCheckout {
            is_default_branch: status["isDefaultBranch"].as_bool()?,
            has_upstream: status["hasUpstream"].as_bool()?,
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
                // TypeScript names the hook only once its file watcher has fired, which on Windows
                // can be after git has ended. The Rust names are asserted by the hook test.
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

/// Returns the events the Rust side reported.
async fn compare_action(
    oracle: &Arc<Mutex<Oracle>>,
    name: &str,
    scenario: &Scenario,
) -> Vec<ActionEvent> {
    let pair = Pair::new(scenario.setup);
    let generated = json!({
        "subject": "Add the thing.",
        "body": "\n  Because it was missing.  \n",
        "branch": "feature/add-the-thing",
    });
    let request = |root: &Path| {
        let mut request = scenario.input.clone();
        request["cwd"] = json!(cwd_text(&root.join("work")));
        request["actionId"] = json!("action-1");
        request
    };

    let ts = oracle.lock().unwrap().call(
        "stacked",
        json!({ "action": request(&pair.ts), "actionId": "action-1", "commit": generated }),
    );
    let ts = ts.get("ok").unwrap_or(&ts).clone();

    let host = Host {
        oracle: Arc::clone(oracle),
        generated,
        requests: Mutex::default(),
    };
    let input: StackedInput = serde_json::from_value(request(&pair.rust)).unwrap();
    let events = Mutex::new(Vec::<ActionEvent>::new());
    let record = |event: &ActionEvent| events.lock().unwrap().push(event.clone());
    let result = run_stacked_action(
        &driver(&pair.state),
        &host,
        &input,
        Some(&record),
        &CancellationToken::new(),
    )
    .await;
    let mut rust = json!({
        "events": serde_json::to_value(&*events.lock().unwrap()).unwrap(),
        "requests": *host.requests.lock().unwrap(),
    });
    match result {
        Ok(result) => rust["result"] = serde_json::to_value(result).unwrap(),
        Err(error) => {
            let tag = match &error {
                StackedError::Manager { .. } => "GitManagerError",
                StackedError::Driver(error) => error.tag(),
                _ => "Host",
            };
            rust["error"] = json!({ "tag": tag, "message": error.to_string() });
        }
    }

    let reported = events.into_inner().unwrap();
    let ts = settled(without_nulls(normalized(&pair.ts, &ts)));
    let rust = settled(without_nulls(normalized(&pair.rust, &rust)));
    if std::env::var_os("VANISH_SHOW_ANSWERS").is_some() {
        let kinds: Vec<&str> = rust["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|event| event["kind"].as_str())
            .collect();
        eprintln!(
            "ANSWER {name}: {kinds:?} lines {} hooks {} {} {}",
            rust["lines"].as_array().map_or(0, Vec::len),
            rust["hooks"].as_array().map_or(0, Vec::len),
            rust["result"]["toast"],
            rust["error"]
        );
    }
    compare(&pair, name, &ts, &rust);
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
type Case = (&'static str, fn(&Path), Value);

async fn compare_all(scenarios: Vec<Case>) -> Vec<ActionEvent> {
    let mut reported = Vec::new();
    let Some(oracle) = Oracle::start_script("stacked.mjs", &pair::IDENTITY) else {
        return reported;
    };
    let oracle = Arc::new(Mutex::new(oracle));
    let only = std::env::var("VANISH_SCENARIO").ok();
    for (name, setup, input) in scenarios {
        if only.as_deref().is_none_or(|only| only == name) {
            reported.extend(compare_action(&oracle, name, &Scenario { setup, input }).await);
        }
    }
    reported
}

#[test]
fn feature_branch_names_match() {
    let Some(mut oracle) = Oracle::start_script("commit.mjs", &[]) else {
        return;
    };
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
    let mut differences = Vec::new();
    for subject in subjects {
        for existing in [&existing[..], &[], &["feature"]] {
            let answer = oracle.call(
                "featureBranchName",
                json!({ "existing": existing, "preferred": subject }),
            );
            let ts = answer["ok"].as_str().unwrap();
            let rust = unused_feature_branch_name(existing.iter().copied(), subject);
            if ts != rust {
                differences.push(format!("{subject:?} {existing:?}: {ts:?} vs {rust:?}"));
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[tokio::test]
async fn commits_match() {
    let long = format!("Subject {}\r\n\r\nBody line\r\n", "x".repeat(90));
    compare_all(vec![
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
    ])
    .await;
}

#[tokio::test]
async fn pushes_match() {
    compare_all(vec![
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
    ])
    .await;
}

#[tokio::test]
async fn feature_branches_match() {
    compare_all(vec![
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
async fn hooks_match() {
    let reported = compare_all(vec![
        ("hook output", talking_hook, json!({ "action": "commit" })),
        ("hook failure", failing_hook, json!({ "action": "commit" })),
        (
            "hook failure on a new branch",
            failing_hook,
            json!({ "action": "commit", "featureBranch": true }),
        ),
    ])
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
