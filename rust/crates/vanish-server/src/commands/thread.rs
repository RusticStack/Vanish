//! `vanish thread`: what a script does with threads, through the tools agents have.

use std::io::Read as _;

use serde::Deserialize;
use serde_json::{Value, json};
use vanish_contracts::{
    ModelSelection, OrchestratorMcpThreadListResult, OrchestratorMcpThreadPullRequest,
    OrchestratorMcpThreadSendResult, OrchestratorMcpThreadSendResultDelivery,
};
use vanish_core::sessions::bridge::grapheme_prefix;

use super::args::{Args, BASE_DIR, Command, JSON, Opt, Word, many, switch, value, word};
use super::folders::{self, Project};
use super::tools::Tools;
use super::wait::{Item, Thread, View, is_over, is_withdrawn};
use super::{Failure, Outcome, note, say, say_json};

const TITLE_CHARS: usize = 80;
const PAGE: u64 = 100;

const THREAD: Word = word("thread", "Thread id");
const MESSAGE: Word = word(
    "message",
    "Message for the agent, or - to read it from standard input",
);
const WAIT: Opt = switch(
    "wait",
    "Wait for the agent to finish and print its reply. Exits with 1 when the run fails or is \
     stopped, and with 2 when it waits for an answer",
);
const OUTPUT_SCHEMA: Opt = value(
    "output-schema",
    "FILE",
    "A file with a JSON Schema that the agent's result has to match; --wait --json prints it as \
     `output`",
);
const PROVIDER: Opt = value(
    "provider",
    "ID",
    "Id of the agent's account in Vanish; goes with --model",
);
const OPTION: Opt = many(
    "option",
    "ID=VALUE",
    "An option of the model, such as reasoningEffort=high (Codex) or effort=high (Claude); may be \
     repeated and needs --provider and --model",
);

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "thread list",
        about: "List a project's threads, newest first",
        words: &[],
        options: &[
            value(
                "project",
                "PROJECT",
                "Project id or a path inside it (default: this folder)",
            ),
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(list(args)),
    },
    Command {
        name: "thread start",
        about: "Start a thread in a project and print its id",
        words: &[
            word("project", "Project id or a path inside it, such as ."),
            MESSAGE,
        ],
        options: &[
            value(
                "title",
                "TEXT",
                "Title of the thread (default: the message's first line)",
            ),
            switch(
                "generate-title",
                "Let Vanish write the title; until then the thread shows --title or the first line",
            ),
            PROVIDER,
            value(
                "model",
                "MODEL",
                "Model (default: the project's); goes with --provider",
            ),
            OPTION,
            value(
                "worktree",
                "BASE",
                "Work in a new Git worktree from this branch, tag or commit instead of the project's \
                 folder",
            ),
            value("branch", "NAME", "Name of the new worktree's branch"),
            OUTPUT_SCHEMA,
            WAIT,
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(start(args)),
    },
    Command {
        name: "thread send",
        about: "Send a message to a thread",
        words: &[THREAD, MESSAGE],
        options: &[
            switch(
                "fresh",
                "Start a new session of the agent without the thread's earlier context",
            ),
            OUTPUT_SCHEMA,
            WAIT,
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(send(args)),
    },
    Command {
        name: "thread show",
        about: "Show a thread's state and its latest messages",
        words: &[THREAD],
        options: &[
            value(
                "messages",
                "COUNT",
                "How many of the latest messages to print (default: 10)",
            ),
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(show(args)),
    },
    Command {
        name: "thread configure",
        about: "Show a thread's provider, model and options, or change them",
        words: &[THREAD],
        options: &[
            PROVIDER,
            value(
                "model",
                "MODEL",
                "Model from the next turn on; goes with --provider",
            ),
            OPTION,
            JSON,
            BASE_DIR,
        ],
        run: |args| Box::pin(configure(args)),
    },
];

async fn project(tools: &Tools, name: &str) -> Result<Project, Failure> {
    folders::containing(&folders::projects(tools).await?, name).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequestPage {
    pull_requests: Vec<OrchestratorMcpThreadPullRequest>,
    next_cursor: Option<String>,
}

/// All pull requests of a thread, of which a list only shows some that are open.
async fn pull_requests(
    tools: &Tools,
    thread_id: &str,
    shown: &mut Option<Vec<OrchestratorMcpThreadPullRequest>>,
    count: Option<u64>,
) -> Outcome {
    let known = shown.as_ref().map_or(0, Vec::len) as u64;
    if count.unwrap_or_default() <= known {
        return Ok(());
    }
    let mut all = Vec::new();
    let mut arguments = json!({ "threadId": thread_id });
    loop {
        let page: PullRequestPage = tools
            .call("list_thread_pull_requests", arguments.clone())
            .await?;
        all.extend(page.pull_requests);
        match page.next_cursor {
            Some(cursor) => arguments["cursor"] = cursor.into(),
            None => break,
        }
    }
    *shown = Some(all);
    Ok(())
}

async fn list(args: &Args) -> Outcome {
    let tools = Tools::open(args).await?;
    let project = project(&tools, args.value("project").unwrap_or(".")).await?;
    let mut threads = Vec::new();
    let mut cursor = Some(0);
    while let Some(from) = cursor {
        let page = json!({
            "projectId": project.id,
            "includeSubagents": true,
            "limit": PAGE,
            "cursor": from,
        });
        let page: OrchestratorMcpThreadListResult = tools.call("vanish_thread_list", page).await?;
        cursor = page.next_cursor;
        threads.extend(page.threads.into_iter().filter(|thread| {
            let relation = thread.relationship_to_parent.as_ref();
            relation.is_none_or(|relation| relation.as_str() != "subagent")
        }));
    }
    if args.json() {
        for thread in &mut threads {
            let count = thread.pull_request_count;
            pull_requests(
                &tools,
                thread.thread_id.as_str(),
                &mut thread.pull_requests,
                count,
            )
            .await?;
        }
        return say_json(&threads);
    }
    for thread in threads {
        let status = match thread.waiting_for_input {
            Some(true) => "needs input",
            _ => thread.status.as_str(),
        };
        say(format!(
            "{}  {status:11}  {}",
            thread.thread_id, thread.title
        ));
    }
    Ok(())
}

fn message(args: &Args) -> Result<String, Failure> {
    let mut text = args.word("message").to_owned();
    if text == "-" {
        text.clear();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|error| Failure::new(format!("Could not read standard input: {error}")))?;
    }
    if text.trim().is_empty() {
        return Err(Failure::new("The message is empty."));
    }
    Ok(text)
}

fn output_schema(args: &Args) -> Result<Option<Value>, Failure> {
    let Some(path) = args.value("output-schema") else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(folders::typed(path)?)
        .map_err(|error| Failure::new(format!("Could not read {path}: {error}")))?;
    let schema: Option<Value> = serde_json::from_str(&text).ok().filter(Value::is_object);
    let schema = schema
        .ok_or_else(|| Failure::new(format!("{path} does not hold a JSON Schema object.")))?;
    Ok(Some(schema))
}

/// Options belong to a model, so they need one. `true` and `false` become booleans, which is
/// all a switch such as `fastMode` accepts.
fn model_selection(args: &Args) -> Result<Option<Value>, Failure> {
    let (provider, model) = match (args.value("provider"), args.value("model")) {
        (Some(provider), Some(model)) => (provider, model),
        (None, None) if args.has("option") => {
            return Err(Failure::new("--option needs --provider and --model."));
        }
        (None, None) => return Ok(None),
        _ => return Err(Failure::new("--provider and --model go together.")),
    };
    let mut options: Vec<(&str, Value)> = Vec::new();
    for entry in args.values("option") {
        let (id, value) = entry.split_once('=').unwrap_or_default();
        let (id, value) = (id.trim(), value.trim());
        if id.is_empty() || value.is_empty() {
            return Err(Failure::new(format!("--option '{entry}' is not ID=VALUE.")));
        }
        if options.iter().any(|(known, _)| *known == id) {
            return Err(Failure::new(format!(
                "--option {id} is given more than once."
            )));
        }
        let value = value
            .parse::<bool>()
            .map_or_else(|_| value.into(), Value::from);
        options.push((id, value));
    }
    let mut selection = json!({ "instanceId": provider, "model": model });
    if !options.is_empty() {
        let options = options
            .into_iter()
            .map(|(id, value)| json!({ "id": id, "value": value }));
        selection["options"] = options.collect();
    }
    Ok(Some(selection))
}

/// The first line of the message, short enough for a list.
fn title_of(message: &str) -> String {
    let ends = ['\r', '\n', '\u{2028}', '\u{2029}'];
    let line = message.trim().split(ends).next().unwrap_or_default().trim();
    if line.chars().count() <= TITLE_CHARS {
        return line.to_owned();
    }
    format!("{}…", grapheme_prefix(line, TITLE_CHARS - 1).trim_end())
}

#[derive(serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Launched {
    thread_id: String,
    project_id: String,
    run_id: Option<String>,
}

async fn start(args: &Args) -> Outcome {
    let message = message(args)?;
    let title = args.value("title").map(|title| title.trim().to_owned());
    let title = title.unwrap_or_else(|| title_of(&message));
    if title.is_empty() {
        return Err(Failure::new("The title is empty."));
    }
    let mut launch = json!({ "title": title, "message": message });
    if args.has("generate-title") {
        launch["generateTitle"] = true.into();
    }
    if let Some(schema) = output_schema(args)? {
        launch["outputSchema"] = schema;
    }
    if let Some(selection) = model_selection(args)? {
        launch["modelSelection"] = selection;
    }
    match (args.value("worktree"), args.value("branch")) {
        (Some(base), branch) => {
            launch["workspaceStrategy"] = json!({ "type": "worktree", "baseRef": base });
            if let Some(branch) = branch {
                launch["workspaceStrategy"]["branch"] = branch.into();
            }
        }
        (None, Some(_)) => return Err(Failure::new("--branch needs --worktree BASE.")),
        (None, None) => {}
    }
    let tools = Tools::open(args).await?;
    launch["projectId"] = project(&tools, args.word("project"))
        .await?
        .id
        .as_str()
        .into();
    let launched: Launched = tools.call("vanish_thread_launch", launch).await?;
    if let (true, Some(run_id)) = (args.has("wait"), &launched.run_id) {
        if !args.json() {
            note(format!("Thread {}", launched.thread_id));
        }
        let thread = Thread {
            tools: &tools,
            id: &launched.thread_id,
        };
        return thread.finish(run_id, true, args.json()).await;
    }
    if args.json() {
        return say_json(&launched);
    }
    say(launched.thread_id);
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Requests {
    request_ids: Vec<String>,
}

#[derive(Deserialize)]
struct Questions {
    questions: Vec<Question>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Question {
    id: String,
    #[serde(default)]
    options: Vec<Choice>,
    #[serde(default)]
    multi_select: bool,
    min_selections: Option<f64>,
    allow_custom_answer: Option<bool>,
}

#[derive(Deserialize)]
struct Choice {
    label: String,
    value: Option<String>,
}

/// The choice the message names, or the message itself where the question takes any text. A
/// question with several choices takes a list.
fn answer_to(question: &Question, message: &str) -> Option<Value> {
    if question.multi_select && question.min_selections.unwrap_or(1.0) > 1.0 {
        return None;
    }
    let takes_text = question.allow_custom_answer != Some(false);
    if takes_text && !question.multi_select {
        return Some(message.into());
    }
    fn value_of(choice: &Choice) -> &str {
        choice.value.as_deref().unwrap_or(&choice.label)
    }
    let text = message.trim();
    // Two choices of an agent may differ only in their white space.
    let exact = question
        .options
        .iter()
        .any(|choice| value_of(choice) == message);
    let mut named: Vec<&str> = match exact {
        true => vec![message],
        false => {
            let choices = question.options.iter();
            let named = choices
                .filter(|choice| choice.label.trim() == text || value_of(choice).trim() == text);
            named.map(value_of).collect()
        }
    };
    named.dedup();
    match named.as_slice() {
        [value] if question.multi_select => Some(json!([value])),
        [value] => Some((*value).into()),
        _ => takes_text.then(|| message.into()),
    }
}

/// A run that waits for an answer never comes to a message queued behind it, so the message is
/// the answer. Gives the id of the question it answered.
async fn answer_question(
    tools: &Tools,
    thread_id: &str,
    message: &str,
    fresh: bool,
) -> Result<Option<String>, Failure> {
    let request = |more: Value| {
        let mut arguments = json!({ "threadId": thread_id });
        if let (Value::Object(arguments), Value::Object(more)) = (&mut arguments, more) {
            arguments.extend(more);
        }
        arguments
    };
    let refuse = |why: &str| {
        Err(Failure::new(format!(
            "Thread {thread_id} is waiting on {why}"
        )))
    };
    let listed: Requests = tools
        .call(
            "vanish_pending_request",
            request(json!({ "action": "list" })),
        )
        .await?;
    let request_id = match listed.request_ids.as_slice() {
        [] => return Ok(None),
        [id] => id,
        several => {
            return refuse(&format!(
                "{} questions. Answer them in Vanish.",
                several.len()
            ));
        }
    };
    if fresh {
        return refuse(
            "a question, so --fresh can't start a new session. Answer the question first (send \
             without --fresh, or in Vanish).",
        );
    }
    let read = json!({ "action": "read", "requestId": request_id });
    let Questions { questions } = tools.call("vanish_pending_request", request(read)).await?;
    let question = match questions.as_slice() {
        [question] => question,
        several => {
            return refuse(&format!(
                "{} questions. Answer them in Vanish.",
                several.len()
            ));
        }
    };
    let Some(answer) = answer_to(question, message) else {
        return refuse("a question this message does not answer. Answer it in Vanish.");
    };
    let answers = Value::Object([(question.id.clone(), answer)].into_iter().collect());
    let respond = json!({ "action": "respond", "requestId": request_id, "answers": answers });
    tools
        .call::<Value>("vanish_pending_request", request(respond))
        .await?;
    Ok(Some(request_id.clone()))
}

async fn send(args: &Args) -> Outcome {
    let message = message(args)?;
    let schema = output_schema(args)?;
    let tools = Tools::open(args).await?;
    let thread_id = args.word("thread").trim();
    let thread = Thread {
        tools: &tools,
        id: thread_id,
    };
    let fresh = args.has("fresh");
    // What runs already is not this message's to wait for.
    let follow = args.has("wait") && thread.is_idle().await?;
    if let Some(request_id) = answer_question(&tools, thread_id, &message, fresh).await? {
        if args.has("wait") {
            let detail = thread.detail().await?;
            if let Some(run_id) = detail.active_run_id.or(detail.latest_run_id) {
                return thread.finish(run_id.as_str(), follow, args.json()).await;
            }
        }
        if args.json() {
            return say_json(&json!({
                "threadId": thread_id,
                "requestId": request_id,
                "delivery": "answered",
            }));
        }
        say("Answered.");
        return Ok(());
    }
    let mut arguments = json!({ "threadId": thread_id, "message": message, "mode": "queue" });
    if fresh {
        arguments["freshContext"] = true.into();
    }
    if let Some(schema) = schema {
        arguments["outputSchema"] = schema;
    }
    let sent: OrchestratorMcpThreadSendResult = tools.call("vanish_thread_send", arguments).await?;
    if args.has("wait") {
        return thread
            .finish(sent.run_id.as_str(), follow, args.json())
            .await;
    }
    if args.json() {
        return say_json(&sent);
    }
    say(match sent.delivery {
        OrchestratorMcpThreadSendResultDelivery::Queued => "Queued.",
        _ => "Sent.",
    });
    Ok(())
}

fn role(item: &Item) -> &'static str {
    match item.r#type.as_str() {
        "assistant_message" => "assistant",
        _ if item
            .created_by
            .as_ref()
            .is_some_and(|by| by.as_str() == "system") =>
        {
            "system"
        }
        _ => "user",
    }
}

fn is_message(item: &Item) -> bool {
    matches!(item.r#type.as_str(), "user_message" | "assistant_message") && !is_withdrawn(item)
}

async fn show(args: &Args) -> Outcome {
    let count: usize = match args.value("messages") {
        None => 10,
        Some(count) => count
            .parse()
            .map_err(|_| Failure::new(format!("--messages takes a number, not {count}.")))?,
    };
    let tools = Tools::open(args).await?;
    let thread = Thread {
        tools: &tools,
        id: args.word("thread").trim(),
    };
    let mut detail = thread.detail().await?;
    let found = |items: &[Item]| items.iter().filter(|item| is_message(item)).count();
    let items = match count {
        0 => Vec::new(),
        _ => {
            thread
                .latest(View::Messages, |items| found(items) >= count)
                .await?
        }
    };
    let mut messages = Vec::new();
    let skipped = found(&items).saturating_sub(count);
    for item in items.iter().filter(|item| is_message(item)).skip(skipped) {
        messages.push((item, thread.full_text(item).await?));
    }
    let status = detail.status.as_str();
    let error = match &detail.latest_run_id {
        Some(run_id) if is_over(status) && status != "completed" => {
            thread.error_of(run_id.as_str()).await?
        }
        _ => None,
    };
    if args.json() {
        let count = detail.pull_request_count;
        pull_requests(&tools, thread.id, &mut detail.pull_requests, count).await?;
        let messages = messages
            .iter()
            .map(|(item, text)| json!({ "role": role(item), "runId": item.run_id, "text": text }));
        return say_json(&json!({
            "thread": detail,
            "messages": messages.collect::<Vec<_>>(),
            "error": error,
        }));
    }
    say(&detail.title);
    say(format!(
        "{}  {status}  {}/{}",
        detail.thread_id, detail.provider_instance_id, detail.model
    ));
    if let Some(path) = &detail.worktree_path {
        say(format!(
            "{}  {path}",
            detail.branch.as_deref().unwrap_or("(no branch)")
        ));
    }
    match detail.pending_request_count {
        0 => {}
        1 => say("Waiting for an answer."),
        count => say(format!("Waiting for {count} answers.")),
    }
    if let Some(error) = error {
        say(format!("Error: {error}"));
    }
    for (item, text) in messages {
        say(format!("\n[{}]\n{text}", role(item)));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Configured {
    model_selection: ModelSelection,
}

async fn configure(args: &Args) -> Outcome {
    let selection = model_selection(args)?;
    let tools = Tools::open(args).await?;
    let thread_id = args.word("thread").trim();
    if let Some(selection) = selection {
        let change = json!({ "threadId": thread_id, "modelSelection": selection });
        tools
            .call::<Value>("vanish_thread_configure", change)
            .await?;
    }
    let Configured { model_selection } = tools
        .call("vanish_thread_configure", json!({ "threadId": thread_id }))
        .await?;
    if args.json() {
        return say_json(&model_selection);
    }
    let mut line = format!("{}/{}", model_selection.instance_id, model_selection.model);
    for option in model_selection
        .options
        .iter()
        .flat_map(|options| &options.0)
    {
        let value = serde_json::to_value(&option.value).unwrap_or_default();
        let value = value
            .as_str()
            .map_or_else(|| value.to_string(), ToOwned::to_owned);
        line.push_str(&format!("  {}={value}", option.id));
    }
    say(line);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::args::read;
    use super::*;

    fn given(name: &str, words: &[&str]) -> Args {
        let command = COMMANDS
            .iter()
            .find(|command| command.name == name)
            .unwrap();
        let words = words.iter().map(|word| (*word).to_owned());
        read(command, words).unwrap().unwrap()
    }

    #[test]
    fn a_title_is_the_first_line_and_not_too_long() {
        assert_eq!(title_of("  Look at it\r\nand more"), "Look at it");
        let long = title_of(&"word ".repeat(40));
        assert!(
            long.chars().count() <= TITLE_CHARS && long.ends_with("word…"),
            "{long}"
        );
    }

    #[test]
    fn a_model_comes_with_its_provider_and_options() {
        let selected = |words: &[&str]| {
            let words = [&["t"], words].concat();
            model_selection(&given("thread configure", &words)).map_err(|failure| failure.says)
        };
        assert_eq!(selected(&[]), Ok(None));
        let whole = [
            "--provider",
            "codex",
            "--model",
            "gpt",
            "--option",
            "fastMode=true",
            "--option",
            "effort=high",
        ];
        assert_eq!(
            selected(&whole).unwrap().unwrap(),
            json!({
                "instanceId": "codex",
                "model": "gpt",
                "options": [{ "id": "fastMode", "value": true }, { "id": "effort", "value": "high" }],
            })
        );
        for (words, error) in [
            (&["--model", "x"][..], "--provider and --model go together."),
            (
                &["--option", "a=b"],
                "--option needs --provider and --model.",
            ),
            (
                &["--provider", "a", "--model", "b", "--option", "c"],
                "--option 'c' is not ID=VALUE.",
            ),
            (
                &[
                    "--provider",
                    "a",
                    "--model",
                    "b",
                    "--option",
                    "c=1",
                    "--option",
                    "c=2",
                ],
                "--option c is given more than once.",
            ),
        ] {
            assert_eq!(selected(words).unwrap_err(), error);
        }
    }

    #[test]
    fn a_message_answers_a_question_as_the_question_wants_it() {
        let question = |more: Value| -> Question {
            let mut question = json!({
                "id": "q",
                "options": [{ "label": "Yes", "value": "y" }, { "label": "No" }],
            });
            question
                .as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            serde_json::from_value(question).unwrap()
        };
        let free = question(json!({}));
        assert_eq!(answer_to(&free, "Yes"), Some("Yes".into()));
        let fixed = question(json!({ "allowCustomAnswer": false }));
        assert_eq!(answer_to(&fixed, " Yes "), Some("y".into()));
        assert_eq!(answer_to(&fixed, "No"), Some("No".into()));
        assert_eq!(answer_to(&fixed, "Perhaps"), None);
        let several = question(json!({ "multiSelect": true }));
        assert_eq!(answer_to(&several, "No"), Some(json!(["No"])));
        assert_eq!(answer_to(&several, "Both"), Some("Both".into()));
        let two = question(json!({ "multiSelect": true, "minSelections": 2 }));
        assert_eq!(answer_to(&two, "Yes"), None);
    }
}
