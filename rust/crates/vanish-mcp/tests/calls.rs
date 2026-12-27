//! Every recorded call of the tools (`fixtures/calls`), made again over HTTP: the same answers and
//! the same commands.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use regex::Regex;
use serde_json::{Value, json};
use support::{World, each_text, placed, recorded};
use vanish_core::testing::differences;
use vanish_mcp::catalog::Catalog;

/// Where this server answers differently on purpose: scenario, step, the differences by the start
/// of their line, and the reason. Everything else of the step still has to be the same.
const DIFFERENT: &[(&str, &[usize], &str, &str)] = &[
    (
        "protocol",
        &[11],
        "$",
        "vanish-http refuses web pages itself",
    ),
    (
        "protocol",
        &[7],
        "$",
        "a program Vanish did not start is let in (tests/outside.rs)",
    ),
    ("protocol", &[15], "$", "a call needs no session"),
    (
        "protocol",
        &[23],
        "list {}: gone [], new [\"html_preview\", \"html_render\", \"vanish_review\"]",
        "the recorded server had no browser for pages and no guide to reviews",
    ),
    ("protocol", &[37], "", "the tools have another order"),
    (
        "tasks",
        &[25],
        "$.answer.body.resultContextTransferId",
        "vanish-core's reactions to commits do not run in this test",
    ),
    (
        "tasks",
        &[23],
        "again",
        "the same: the task's own row stays open",
    ),
    ("tasks", &[24], "$.commands", "the same"),
    ("schedule", &[7], "$.commands", "the same"),
    ("read", &[9], "$.commands", "the same"),
    (
        "read",
        &[47, 48],
        "$.answer.body.projects[0].",
        "nor does the search for a project's other repositories",
    ),
    (
        "read",
        &[31],
        "$.answer.body.message",
        "a link of this chat's own computer is named as such",
    ),
    (
        "requests",
        &[16],
        "$.answer.body.file",
        "the test's own store",
    ),
    (
        "launch",
        &[14],
        "$.answer.body.",
        "a signed address with its time",
    ),
    (
        "launch",
        &[8],
        "$.answer.body",
        "the recording has slashes there",
    ),
    (
        "launch",
        &[4, 6, 7, 10, 12],
        "$.commands",
        "a launched thread is recorded in its caller's timeline",
    ),
    (
        "launch",
        &[17, 18, 19],
        "$",
        "the recording had no Git worktrees",
    ),
    (
        "claude",
        &[12, 13, 14],
        "$",
        "a tool that is not listed says why instead of being unknown",
    ),
    (
        "claude",
        &[6, 7],
        "list",
        "the recorded server had no workflows",
    ),
    ("limited", &[17], "$", "the same"),
    ("read", &[68], "$", "the same"),
];

/// How the recorded server spoke of the user's other computers, and how this one does.
const COMPUTERS: (&str, &str) = (
    "belong to one environment: for a thread on a linked one,",
    "belong to one computer: for a thread on another one,",
);

/// Said by a server that is linked to others or has clients with rights of their own.
const LEFT_OUT: [&str; 3] = [
    " For linked calls, this limit is also capped by the link's approved access.",
    " or a full-access client",
    "Accepted arguments: environmentId, ",
];

/// The found differences that are not on purpose.
fn unexpected(scenario: &str, step: usize, found: Vec<String>) -> Vec<String> {
    let on_purpose = |line: &String| {
        DIFFERENT.iter().any(|(of, steps, start, _)| {
            *of == scenario && steps.contains(&step) && line.starts_with(start)
        })
    };
    found.into_iter().filter(|line| !on_purpose(line)).collect()
}

/// What a call may wait at most, instead of the recorded time, which was not real.
const SHORT_WAIT: u64 = 300;

/// Takes out what is random, and the times of calls whose recording had its own clock.
struct Plain {
    root: String,
    port: Regex,
    uuid: Regex,
    id: Regex,
    time: Regex,
}

impl Plain {
    fn new(world: &World) -> Self {
        Self {
            root: world.root.to_string_lossy().into_owned(),
            port: Regex::new(r"127\.0\.0\.1:\d+").unwrap(),
            uuid: Regex::new("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
                .unwrap(),
            id: Regex::new(r":[0-9A-Za-z]{22}\b").unwrap(),
            time: Regex::new(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z").unwrap(),
        }
    }

    fn text(&self, text: &str, times: bool) -> String {
        let slashes = self.root.replace('\\', "/");
        let mut text = text
            .replace(&self.root, "<root>")
            .replace(&slashes, "<root>");
        if text.contains("<root>") {
            text = text.replace('\\', "/");
        }
        text = text.replace(COMPUTERS.0, COMPUTERS.1);
        for left_out in LEFT_OUT {
            let kept = left_out.strip_suffix("environmentId, ").unwrap_or_default();
            text = text.replace(left_out, kept);
        }
        let text = self.port.replace_all(&text, "127.0.0.1:<port>");
        let text = self.uuid.replace_all(&text, "<uuid>");
        let text = self.id.replace_all(&text, ":<id>");
        if times {
            return text.into_owned();
        }
        self.time.replace_all(&text, "<time>").into_owned()
    }

    fn value(&self, value: &Value, times: bool) -> Value {
        let mut value = value.clone();
        each_text(&mut value, &|text| self.text(text, times));
        value
    }

    /// What a model gets of an answer.
    fn answer(&self, reply: &Value, failed: bool, times: bool) -> Value {
        if failed {
            let known = json!({ "code": reply["code"], "message": reply["message"] });
            return self.value(&known, times);
        }
        let said = reply["content"][0]["text"].as_str().unwrap_or_default();
        let body = match reply.get("structuredContent") {
            Some(body) => body.clone(),
            None => serde_json::from_str(said).unwrap_or_else(|_| json!(said)),
        };
        let error = reply["isError"].as_bool().unwrap_or(false);
        self.value(&json!({ "isError": error, "body": body }), times)
    }
}

/// What the command that made this event is called here.
fn project_command(event: &str) -> Option<&'static str> {
    match event {
        "project.created" => Some("project.create"),
        "project.meta-updated" => Some("project.meta.update"),
        "project.deleted" => Some("project.delete"),
        _ => None,
    }
}

/// A launch goes on after its answer, so these commands belong to no step.
fn is_later(id: &str) -> bool {
    id.contains(":progress:")
        || (id.starts_with("mcp:launch:")
            && [":workspace", ":release"]
                .iter()
                .any(|end| id.ends_with(end)))
}

/// The commands of a step in their order, each once, as id and type.
fn commands(did: &Value, plain: &Plain, seen: &mut HashSet<String>) -> Vec<String> {
    let mut found = Vec::new();
    for entry in did.as_array().into_iter().flatten() {
        let command = &entry["command"];
        let sent = matches!(entry["k"].as_str(), Some("dispatch")) && entry.get("error").is_none();
        if let (true, Some(id)) = (sent, command["commandId"].as_str())
            && seen.insert(id.to_owned())
        {
            let kind = command["type"].as_str().unwrap_or("?");
            found.push(format!("{} {kind}", plain.text(id, true)));
        }
        for event in entry["events"].as_array().into_iter().flatten() {
            // Sent by the service itself, where nothing was recorded but its events.
            let stops = |id: &str| id.contains(":cancel-task:");
            let kind = match event["commandId"].as_str() {
                Some(id) if stops(id) => Some("thread.stop"),
                _ => project_command(event["type"].as_str().unwrap_or_default()),
            };
            if let (Some(kind), Some(id)) = (kind, event["commandId"].as_str())
                && seen.insert(id.to_owned())
            {
                found.push(format!("{} {kind}", plain.text(id, true)));
            }
        }
        found.extend(commands(&entry["inner"], plain, seen));
    }
    found
}

fn seconds(step: &Value) -> i64 {
    let advance = step["advance"]
        .as_str()
        .and_then(|text| text.split(' ').next());
    advance.map_or(0, |number| number.parse().unwrap()) + step["waited"].as_i64().unwrap_or(0)
}

/// Runs a scenario. With `twice` every call that names its request is made again at once, which
/// must change nothing.
async fn replay(scenario: &str, twice: bool) {
    let steps = recorded(scenario);
    let mut settings = steps[0]["settings"].clone();
    // Thread groups were off in the recorded server until the user turned them on.
    if settings["threadGroupsEnabled"].is_null() {
        settings["threadGroupsEnabled"] = false.into();
    }
    let world = World::new(&settings).await;
    let plain = Plain::new(&world);
    let catalog = Catalog::load().unwrap();
    let mut callers: HashMap<String, String> = HashMap::new();
    let mut projects: HashMap<String, String> = HashMap::new();
    let (mut seen, mut known) = (HashSet::new(), HashSet::new());
    let mut wrong: Vec<String> = Vec::new();
    let mut to_come: HashSet<String> = HashSet::new();
    for (at, step) in steps.iter().enumerate() {
        let step = placed(step, &world);
        let token = |thread: &str| {
            let instance = callers.get(thread).map_or("codex", String::as_str);
            world.token(thread, instance)
        };
        let own = step["headers"].as_object().cloned().unwrap_or_default();
        let headers: Vec<(&str, &str)> = own
            .iter()
            .filter(|(name, _)| *name != "authorization")
            .map(|(name, value)| (name.as_str(), value.as_str().unwrap()))
            .collect();
        match step["k"].as_str().unwrap() {
            "project" => world.project(&step["event"]["payload"]).await,
            "seed" => world.seed(&step["events"]).await,
            "caller" => {
                let text = |name: &str| step[name].as_str().unwrap().to_owned();
                callers.insert(text("threadId"), text("instance"));
            }
            "raw" => {
                let bearer = own
                    .get("authorization")
                    .and_then(Value::as_str)
                    .map(|value| {
                        let (scheme, given) = value.split_once(' ').unwrap();
                        match given.strip_prefix("token:") {
                            Some(thread) => format!("{scheme} {}", token(thread)),
                            None => value.to_owned(),
                        }
                    });
                let mut headers = headers;
                headers.extend(bearer.as_deref().map(|value| ("authorization", value)));
                let body = match &step["body"] {
                    Value::String(text) => text.clone(),
                    body => body.to_string(),
                };
                let reply = world.client.post(&headers, &body).await;
                let expected = step["answer"].as_str().unwrap_or_default();
                let expected = json!({
                    "status": step["status"],
                    "authenticate": step["authenticate"],
                    "body": serde_json::from_str(expected).unwrap_or_else(|_| json!(expected)),
                });
                let actual = json!({
                    "status": reply.status,
                    "authenticate": reply.header("www-authenticate"),
                    "body": match reply.message() {
                        Value::Null => json!(reply.body),
                        message => message,
                    },
                });
                let ignored = [
                    "_tag",
                    "capabilities",
                    "serverInfo",
                    "_meta",
                    "instructions",
                ];
                let found = differences(&expected, &actual, &ignored);
                let found = unexpected(scenario, at, found);
                if !found.is_empty() {
                    wrong.push(format!("{at} {}:\n  {}", step["note"], found.join("\n  ")));
                }
            }
            "list" => {
                let token = token(step["as"].as_str().unwrap());
                let reply = world
                    .client
                    .request(&token, &headers, "tools/list", json!({}))
                    .await;
                let message = reply.message();
                let names = |tools: &Value, of: &str| {
                    let name = |tool: &Value| match of {
                        "" => tool.as_str().unwrap().to_owned(),
                        of => tool[of].as_str().unwrap().to_owned(),
                    };
                    let mut names: Vec<String> =
                        tools.as_array().unwrap().iter().map(name).collect();
                    names.retain(|name| catalog.get(name).is_some());
                    names.sort();
                    names
                };
                let (expected, actual) = (
                    names(&step["names"], ""),
                    names(&message["result"]["tools"], "name"),
                );
                let only = |these: &[String], others: &[String]| -> Vec<String> {
                    let new = |name: &&String| !others.contains(name);
                    these.iter().filter(new).cloned().collect()
                };
                if expected != actual {
                    let (gone, new) = (only(&expected, &actual), only(&actual, &expected));
                    let found = vec![format!("list {own:?}: gone {gone:?}, new {new:?}")];
                    let found = unexpected(scenario, at, found);
                    wrong.extend(found.iter().map(|line| format!("{at} {line}")));
                }
            }
            "call" => {
                let tool = step["tool"].as_str().unwrap();
                let (mut arguments, waits) = (step["arguments"].clone(), seconds(&step));
                let can_wait = matches!(
                    tool,
                    "vanish_thread_wait" | "delegate_task" | "request_secret"
                );
                if waits > 0 && can_wait {
                    let least = if tool == "request_secret" { 1000 } else { 0 };
                    arguments["timeoutMs"] = json!(SHORT_WAIT.max(least));
                }
                // The ids of new projects are random.
                each_text(&mut arguments, &|text| {
                    projects
                        .get(text)
                        .cloned()
                        .unwrap_or_else(|| text.to_owned())
                });
                // The recorded preparation of an earlier launch was over before this answer.
                let mut before = commands(&step["did"], &plain, &mut seen.clone());
                before.retain(|command| {
                    let id = command.split(' ').next().unwrap_or_default();
                    let launch: Vec<&str> = id.split(':').take(3).collect();
                    is_later(id) && known.contains(&launch.join(":"))
                });
                let over = async {
                    loop {
                        let sent = world.commands().await;
                        let is_sent = |command: &String| {
                            let id = command.split(' ').next().unwrap_or_default();
                            sent.iter().any(|(one, _)| plain.text(one, true) == id)
                        };
                        if before.iter().all(is_sent) {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                };
                let over = tokio::time::timeout(Duration::from_secs(60), over).await;
                assert!(over.is_ok(), "{at}: never came: {before:?}");
                let token = token(step["as"].as_str().unwrap());
                let reply = world.client.call(&token, &headers, tool, &arguments).await;
                let message = reply.message();
                let failed = message.get("error").is_some();
                let result = &message[if failed { "error" } else { "result" }];
                let mut sent = commands(&step["did"], &plain, &mut seen);
                sent.retain(|command| {
                    let id = command.split(' ').next().unwrap_or_default();
                    let later = is_later(id);
                    if later {
                        to_come.insert(id.to_owned());
                    }
                    !later
                });
                let expected = json!({
                    "failed": step["failed"],
                    "answer": plain.answer(&step["reply"], step["failed"] == true, waits == 0),
                    "commands": sent,
                });
                let new = |known: &mut HashSet<String>, all: Vec<(String, String)>| {
                    all.into_iter()
                        .filter(|(id, _)| known.insert(id.clone()) && !is_later(id))
                        .map(|(id, kind)| format!("{} {kind}", plain.text(&id, true)))
                        .collect::<Vec<String>>()
                };
                let actual = json!({
                    "failed": failed,
                    "answer": plain.answer(result, failed, waits == 0),
                    "commands": new(&mut known, world.commands().await),
                });
                if tool == "tool_search" {
                    // The tools that are gone made room for others; the texts are compared in
                    // `tests/catalog.rs`.
                    let names = |answer: &Value| -> Vec<String> {
                        let tools = answer["answer"]["body"]["tools"].as_array();
                        let name = |one: &Value| one["name"].as_str().map(str::to_owned);
                        let mut names: Vec<String> =
                            tools.into_iter().flatten().filter_map(name).collect();
                        names.retain(|name| catalog.get(name).is_some());
                        names
                    };
                    let (recorded, mut found) = (names(&expected), names(&actual));
                    found.truncate(recorded.len());
                    if recorded != found {
                        let found = vec![format!("{recorded:?}\n  {found:?}")];
                        let found = unexpected(scenario, at, found);
                        wrong.extend(
                            found
                                .iter()
                                .map(|line| format!("{at} {arguments}:\n  {line}")),
                        );
                    }
                    continue;
                }
                if tool == "vanish_project_create" {
                    let id = |reply: &Value| {
                        reply["structuredContent"]["id"].as_str().map(str::to_owned)
                    };
                    projects.extend(id(&step["reply"]).zip(id(result)));
                }
                let mut found = differences(&expected, &actual, &["machine"]);
                if found.iter().any(|line| line.starts_with("$.commands")) {
                    let lists = [&expected["commands"], &actual["commands"]];
                    found.retain(|line| !line.starts_with("$.commands"));
                    found.push(format!("$.commands: {}\n    {}", lists[0], lists[1]));
                }
                let found = unexpected(scenario, at, found);
                if !found.is_empty() {
                    wrong.push(format!(
                        "{at} {tool} {arguments}:\n  {}",
                        found.join("\n  ")
                    ));
                }
                if twice && arguments.get("clientRequestId").is_some() && waits == 0 {
                    let again = world.client.call(&token, &headers, tool, &arguments).await;
                    let more = new(&mut known, world.commands().await);
                    if !more.is_empty() {
                        let found = vec![format!("again {tool}: {more:?} {}", again.body)];
                        let found = unexpected(scenario, at, found);
                        wrong.extend(found.iter().map(|line| format!("{at} {line}")));
                    }
                }
                world.clock.advance(1000 * (1 + waits));
            }
            _ => {}
        }
    }
    let done = async {
        while !to_come.is_empty() {
            for (id, _) in world.commands().await {
                to_come.remove(&plain.text(&id, true));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    if tokio::time::timeout(Duration::from_secs(60), done)
        .await
        .is_err()
    {
        wrong.push(format!("never sent: {to_come:?}"));
    }
    world.stop().await;
    assert!(
        wrong.is_empty(),
        "{} steps differ\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

macro_rules! scenarios {
    ($($name:ident)*) => {
        $(#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() {
            replay(stringify!($name), false).await;
        })*

        mod twice {
            $(#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $name() {
                super::replay(stringify!($name), true).await;
            })*
        }
    };
}

scenarios!(protocol read tasks limited threads requests schedule projects pulls launch claude);
