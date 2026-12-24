//! Every recorded call of the TypeScript server's tools, made again over HTTP: the same answers and
//! the same commands (`tests/record` made the recordings).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::collections::{HashMap, HashSet};

use regex::Regex;
use serde_json::{Value, json};
use support::{World, each_text, placed, recorded};
use vanish_core::testing::differences;
use vanish_mcp::catalog::Catalog;

/// Where this server answers differently on purpose: scenario, step, reason. The step still runs.
const DIFFERENT: &[(&str, usize, &str)] = &[];

/// What a call may wait at most, instead of the recorded time, which was not real.
const SHORT_WAIT: u64 = 300;

/// Takes out what is random, and the times of calls whose recording had its own clock.
struct Plain {
    root: String,
    uuid: Regex,
    id: Regex,
    time: Regex,
}

impl Plain {
    fn new(world: &World) -> Self {
        Self {
            root: world.root.to_string_lossy().into_owned(),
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
    let world = World::new(&steps[0]["settings"]).await;
    let plain = Plain::new(&world);
    let catalog = Catalog::load().unwrap();
    let mut callers: HashMap<String, String> = HashMap::new();
    let (mut seen, mut known) = (HashSet::new(), HashSet::new());
    let mut wrong: Vec<String> = Vec::new();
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
                if !found.is_empty()
                    && !DIFFERENT
                        .iter()
                        .any(|(of, n, _)| *of == scenario && *n == at)
                {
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
                if expected != actual {
                    wrong.push(format!("{at} list {own:?}:\n  {expected:?}\n  {actual:?}"));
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
                    arguments["timeoutMs"] = json!(SHORT_WAIT);
                }
                let token = token(step["as"].as_str().unwrap());
                let reply = world.client.call(&token, &headers, tool, &arguments).await;
                let message = reply.message();
                let failed = message.get("error").is_some();
                let result = &message[if failed { "error" } else { "result" }];
                let expected = json!({
                    "failed": step["failed"],
                    "answer": plain.answer(&step["reply"], step["failed"] == true, waits == 0),
                    "commands": commands(&step["did"], &plain, &mut seen),
                });
                let new = |known: &mut HashSet<String>, all: Vec<(String, String)>| {
                    all.into_iter()
                        .filter(|(id, _)| known.insert(id.clone()))
                        .map(|(id, kind)| format!("{} {kind}", plain.text(&id, true)))
                        .collect::<Vec<String>>()
                };
                let actual = json!({
                    "failed": failed,
                    "answer": plain.answer(result, failed, waits == 0),
                    "commands": new(&mut known, world.commands().await),
                });
                let found = differences(&expected, &actual, &["machine"]);
                let on_purpose = DIFFERENT
                    .iter()
                    .any(|(of, n, _)| *of == scenario && *n == at);
                if !found.is_empty() && !on_purpose {
                    wrong.push(format!(
                        "{at} {tool} {arguments}:\n  {}",
                        found.join("\n  ")
                    ));
                }
                if twice && arguments.get("clientRequestId").is_some() && waits == 0 {
                    let again = world.client.call(&token, &headers, tool, &arguments).await;
                    let more = new(&mut known, world.commands().await);
                    if !more.is_empty() {
                        wrong.push(format!("{at} {tool} again: {more:?} {}", again.body));
                    }
                }
                world.clock.advance(1000 * (1 + waits));
            }
            _ => {}
        }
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
