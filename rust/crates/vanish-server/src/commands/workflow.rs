//! `vanish workflow`: durable workflow runs, through the tool agents have.

use serde::Deserialize;
use serde_json::{Value, json};

use super::args::{Args, BASE_DIR, Command, JSON, Word, maybe, value, word};
use super::tools::Tools;
use super::{Failure, Outcome, note, say, say_json};

const TOOL: &str = "vanish_workflow";
const STATES: [&str; 7] = [
    "running",
    "waiting",
    "paused",
    "completed",
    "stopped",
    "skipped",
    "cancelled",
];
const RUN: Word = word("run", "Run id");

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "workflow start",
        about: "Start a run of a workflow and print it",
        words: &[word("workflow", "Name of the workflow")],
        options: &[
            value(
                "key",
                "KEY",
                "Required. Names this run: starting again with the same key is the same run, not a \
                 second one",
            ),
            value("input", "JSON", "What the run gets (default: {})"),
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(start(args)),
    },
    Command {
        name: "workflow list",
        about: "List runs, newest first",
        words: &[],
        options: &[
            value(
                "status",
                "STATE",
                "Only runs in this state: running, waiting, paused, completed, stopped, skipped or \
                 cancelled. Skipped runs are listed only with `skipped`, unless another run started \
                 them",
            ),
            value("tag", "TAG", "Only runs their workflow gave this tag"),
            value(
                "subject",
                "SUBJECT",
                "Only runs about this: the web address of their subject, or a thread id",
            ),
            value("limit", "COUNT", "At most this many runs, 1 to 500"),
            value(
                "before",
                "RUN",
                "Only runs after this one in the list: the last of a page",
            ),
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(list(args)),
    },
    Command {
        name: "workflow show",
        about: "Show a run and its steps",
        words: &[RUN],
        options: &[JSON, BASE_DIR],
        run: |args| Box::pin(show(args)),
    },
    Command {
        name: "workflow resume",
        about: "Run the failed step of a paused run again",
        words: &[RUN],
        options: &[JSON, BASE_DIR],
        run: |args| Box::pin(steer(args, "resume")),
    },
    Command {
        name: "workflow cancel",
        about: "Cancel a run",
        words: &[RUN],
        options: &[
            value("reason", "TEXT", "Why, kept with the run"),
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(steer(args, "cancel")),
    },
    Command {
        name: "workflow signal",
        about: "Wake a waiting run, or answer its question",
        words: &[word(
            "value",
            "What the wait gets, as JSON. A question takes {\"choice\": ...}",
        )],
        options: &[
            value("run", "RUN", "Run id; goes with --wait"),
            value("wait", "NAME", "The wait's or question's name in that run"),
            value(
                "workflow",
                "NAME",
                "Workflow, when the run is not known; goes with --channel",
            ),
            value("channel", "NAME", "The channel the wait opened with"),
            value(
                "id",
                "ID",
                "Names this signal: sending it again with the same id is the same signal",
            ),
            BASE_DIR,
        ],
        run: |args| Box::pin(signal(args)),
    },
    Command {
        name: "workflow questions",
        about: "List the questions runs ask a person",
        words: &[],
        options: &[
            value(
                "kind",
                "KIND",
                "Only questions of this kind, as the workflow's `asks` names it",
            ),
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(questions(args)),
    },
    Command {
        name: "workflow withdraw",
        about: "End a run's open question unanswered, as if it had timed out",
        words: &[],
        options: &[
            value("run", "RUN", "Run id"),
            value("wait", "NAME", "The question's name in that run"),
            value("reason", "TEXT", "Why, kept with the question's step"),
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(withdraw(args)),
    },
    Command {
        name: "workflow hooks",
        about: "List the web addresses that start runs. Each holds its hook's secret",
        words: &[maybe("workflow", "Only hooks of this workflow")],
        options: &[JSON, BASE_DIR],
        run: |args| Box::pin(hooks(args)),
    },
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    run_id: String,
    workflow: String,
    title: String,
    status: String,
    detail: Option<String>,
    parent_run_id: Option<String>,
    ended_at: Option<Value>,
    result: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Step {
    name: String,
    kind: String,
    status: String,
    #[serde(default)]
    attempts: u64,
    detail: Option<String>,
}

fn read<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, Failure> {
    serde_json::from_value(value.clone()).map_err(|error| {
        Failure::new(format!(
            "The server's answer is not what this program expects: {error}. Is one of them older?"
        ))
    })
}

fn line(parts: &[&str]) -> String {
    parts.join("  ").trim_end().to_owned()
}

fn run_line(run: &Run) -> String {
    let status = format!("{:9}", run.status);
    let detail = run.detail.as_deref().unwrap_or_default();
    line(&[&run.run_id, &status, &run.workflow, &run.title, detail])
}

/// `{run, steps}`, as every action on one run answers.
fn print(result: &Value, as_json: bool) -> Outcome {
    if as_json {
        return say_json(result);
    }
    let run: Run = read(&result["run"])?;
    say(run_line(&run));
    for step in read::<Vec<Step>>(&result["steps"])? {
        let tries = match step.attempts {
            0 | 1 => String::new(),
            tries => format!("  ({tries} tries)"),
        };
        let detail = step
            .detail
            .map(|detail| format!("  {detail}"))
            .unwrap_or_default();
        say(format!(
            "  {:9}  {:5}  {}{tries}{detail}",
            step.status, step.kind, step.name
        ));
    }
    match run.result {
        Some(result) => say_json(&result),
        None => Ok(()),
    }
}

fn as_json(text: &str, what: &str) -> Result<Value, Failure> {
    serde_json::from_str(text)
        .map_err(|error| Failure::new(format!("{what} is not valid JSON: {error}")))
}

/// The arguments of an action, with the options that are given under the names the tool has.
fn with(args: &Args, mut arguments: Value, options: &[(&str, &str)]) -> Value {
    for (option, name) in options {
        if let Some(value) = args.value(option) {
            arguments[*name] = value.into();
        }
    }
    arguments
}

async fn start(args: &Args) -> Outcome {
    let input = as_json(args.value("input").unwrap_or("{}"), "--input")?;
    let key = args.value("key").unwrap_or_default();
    if key.trim().is_empty() {
        return Err(Failure::new("--key KEY is missing: it names the run."));
    }
    let start = json!({
        "action": "start",
        "workflow": args.word("workflow"),
        "input": input,
        "idempotencyKey": key,
    });
    let started: Value = Tools::open(args).await?.call(TOOL, start).await?;
    print(&started, args.json())
}

async fn list(args: &Args) -> Outcome {
    let mut list = with(
        args,
        json!({ "action": "list" }),
        &[
            ("status", "status"),
            ("tag", "tag"),
            ("subject", "subject"),
            ("before", "before"),
        ],
    );
    if let Some(status) = args
        .value("status")
        .filter(|status| !STATES.contains(status))
    {
        return Err(Failure::new(format!(
            "--status {status} is not one of {}.",
            STATES.join(", ")
        )));
    }
    if let Some(limit) = args.value("limit") {
        let limit = limit
            .parse::<u64>()
            .ok()
            .filter(|limit| (1..=500).contains(limit));
        let limit = limit.ok_or_else(|| Failure::new("--limit takes a number from 1 to 500."))?;
        list["limit"] = limit.into();
    }
    let listed: Value = Tools::open(args).await?.call(TOOL, list).await?;
    let runs = listed["runs"].as_array().cloned().unwrap_or_default();
    let last = runs.last().and_then(|run| run["runId"].as_str());
    if let (Some(true), Some(last)) = (listed["more"].as_bool(), last) {
        note(format!(
            "More runs follow: pass --before {last} for the next page."
        ));
    }
    let mut shown = Vec::new();
    for value in runs {
        let run: Run = read(&value)?;
        // A workflow skips what was never its to do, and that is most of what a trigger brings.
        if args.has("status") || run.status != "skipped" || run.parent_run_id.is_some() {
            shown.push((run, value));
        }
    }
    if args.json() {
        return say_json(
            &shown
                .into_iter()
                .map(|(_, value)| value)
                .collect::<Vec<_>>(),
        );
    }
    for (run, _) in shown {
        say(run_line(&run));
    }
    Ok(())
}

async fn run(tools: &Tools, run_id: &str) -> Result<Value, Failure> {
    tools
        .call(TOOL, json!({ "action": "read", "runId": run_id }))
        .await
}

async fn show(args: &Args) -> Outcome {
    let run = run(&Tools::open(args).await?, args.word("run")).await?;
    print(&run, args.json())
}

/// Resumes or cancels, and says so when that would leave the run as it is.
async fn steer(args: &Args, action: &str) -> Outcome {
    let tools = Tools::open(args).await?;
    let before = run(&tools, args.word("run")).await?;
    let now: Run = read(&before["run"])?;
    let acts = match action {
        "cancel" => now.ended_at.is_none(),
        _ => now.status == "paused",
    };
    if !acts {
        note(format!(
            "Run {} is {}; nothing to {action}.",
            now.run_id, now.status
        ));
        return print(&before, args.json());
    }
    let change = json!({ "action": action, "runId": args.word("run") });
    let change = with(args, change, &[("reason", "reason")]);
    let after: Value = tools.call(TOOL, change).await?;
    print(&after, args.json())
}

async fn signal(args: &Args) -> Outcome {
    let value = as_json(args.word("value"), "The value")?;
    let given = |names: [&str; 2]| names.map(|name| args.has(name));
    match (given(["run", "wait"]), given(["workflow", "channel"])) {
        ([true, true], [false, false]) | ([false, false], [true, true]) => {}
        _ => {
            return Err(Failure::new(
                "Address a signal with --run and --wait, or with --workflow and --channel.",
            ));
        }
    }
    let signal = with(
        args,
        json!({ "action": "signal", "value": value }),
        &[
            ("run", "runId"),
            ("wait", "wait"),
            ("workflow", "workflow"),
            ("channel", "channel"),
            ("id", "signalId"),
        ],
    );
    let sent: Value = Tools::open(args).await?.call(TOOL, signal).await?;
    say(
        match (
            sent["alreadyDelivered"].as_bool(),
            sent["delivery"].as_str(),
        ) {
            (Some(true), _) => "Already delivered.",
            (_, Some("delivered")) => "Delivered.",
            _ => "Kept until a run waits for it.",
        },
    );
    Ok(())
}

async fn questions(args: &Args) -> Outcome {
    let ask = with(args, json!({ "action": "questions" }), &[("kind", "kind")]);
    let asked: Value = Tools::open(args).await?.call(TOOL, ask).await?;
    if args.json() {
        return say_json(&asked["questions"]);
    }
    for question in asked["questions"].as_array().into_iter().flatten() {
        let text = |name: &str| question[name].as_str().unwrap_or_default();
        say(line(&[text("runId"), text("name"), text("kind")]));
        say_json(&question["request"])?;
    }
    Ok(())
}

async fn withdraw(args: &Args) -> Outcome {
    let (Some(run_id), Some(wait)) = (args.value("run"), args.value("wait")) else {
        return Err(Failure::new("Name the question with --run and --wait."));
    };
    let end = json!({ "action": "withdraw", "runId": run_id, "wait": wait });
    let end = with(args, end, &[("reason", "reason")]);
    let mut after: Value = Tools::open(args).await?.call(TOOL, end).await?;
    let done = after
        .as_object_mut()
        .and_then(|after| after.shift_remove("withdrawal"));
    if done == Some("not_open".into()) {
        note(format!(
            "Run {run_id} has no open question \"{wait}\"; nothing to withdraw."
        ));
    }
    print(&after, args.json())
}

async fn hooks(args: &Args) -> Outcome {
    let listed: Value = Tools::open(args)
        .await?
        .call(TOOL, json!({ "action": "hooks" }))
        .await?;
    let hooks = listed["hooks"].as_array().cloned().unwrap_or_default();
    let of = args.maybe("workflow");
    let hooks = hooks
        .into_iter()
        .filter(|hook| of.is_none() || hook["workflow"].as_str() == of);
    let hooks: Vec<Value> = hooks.collect();
    if args.json() {
        return say_json(&hooks);
    }
    for hook in hooks {
        let text = |name: &str| hook[name].as_str().unwrap_or_default();
        say(line(&[text("workflow"), text("name"), text("path")]));
    }
    Ok(())
}
