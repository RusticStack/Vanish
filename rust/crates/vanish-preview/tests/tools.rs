//! The browser tools against what the original answered on the same invented pages
//! (`fixtures/scenarios.json`, `fixtures/tools.json`).
//!
//! `VANISH_TEST_BROWSER=<chrome-headless-shell> cargo test -p vanish-preview --test tools -- --ignored`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Value, json};
use support::{Reply, Site, caller, preview};
use vanish_preview::ToolContent;

fn read(path: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn page(page: &Value, port: u16) -> Reply {
    let text = |name: &str| page.get(name).and_then(Value::as_str);
    let body = page.as_str().or_else(|| text("body")).unwrap();
    let body = body.replace("{port}", &port.to_string());
    let kind = text("type").unwrap_or("text/html; charset=utf-8");
    let status = page.get("status").and_then(Value::as_u64).unwrap_or(200);
    let mut reply = Reply::of(kind, body.as_bytes()).status(u16::try_from(status).unwrap());
    for (name, value) in page
        .get("headers")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        reply = reply.header(name, value.as_str().unwrap());
    }
    reply
}

/// Tabs, ports, times and sizes in bytes differ from run to run.
struct Plain {
    port: String,
    tabs: BTreeMap<String, String>,
}

static TAB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"tab_[0-9a-z_-]{6,}").unwrap());
static TIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z").unwrap());

/// `{ref2:Name}`: the second element with this name in the last snapshot.
static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{ref(\d):([^}]+)\}").unwrap());
/// Every snapshot's references begin differently, and the actions have names of their own.
static PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bref=[0-9a-z]{2}-[0-9a-z]+-[0-9a-z]+-").unwrap());
static UUID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}").unwrap());

impl Plain {
    fn text(&mut self, text: &str) -> String {
        let text = text.replace(&format!(":{}", self.port), ":PORT");
        let text = TIME.replace_all(&text, "TIME");
        let text = PREFIX.replace_all(&text, "ref=");
        let text = TAB.replace_all(&text, |found: &regex::Captures<'_>| {
            let next = format!("TAB{}", self.tabs.len() + 1);
            self.tabs.entry(found[0].to_owned()).or_insert(next).clone()
        });
        UUID.replace_all(&text, "ID").into_owned()
    }

    fn value(&mut self, value: &Value) -> Value {
        match value {
            Value::String(text) => match serde_json::from_str::<Value>(text) {
                Ok(inner @ (Value::Object(_) | Value::Array(_))) => {
                    json!({ "json": self.value(&inner) })
                }
                _ => self.text(text).into(),
            },
            Value::Array(items) => items.iter().map(|item| self.value(item)).collect(),
            Value::Object(fields) => {
                // In one order, so that tabs get their numbers alike.
                let sorted: BTreeMap<&String, &Value> = fields.iter().collect();
                sorted
                    .into_iter()
                    .filter(|(name, _)| {
                        !matches!(
                            name.as_str(),
                            "durationMs" | "startedAt" | "completedAt" | "timestamp" | "createdAt"
                        )
                    })
                    .map(|(name, value)| {
                        let mut value = self.value(value);
                        // Answers to requests made at once come in any order.
                        if name == "networkEntries"
                            && let Value::Array(entries) = &mut value
                        {
                            entries.sort_by_key(Value::to_string);
                        }
                        (name.clone(), value)
                    })
                    .collect()
            }
            other => other.clone(),
        }
    }
}

/// The places where two values differ.
fn differences(at: &str, ours: &Value, theirs: &Value, out: &mut Vec<String>) {
    match (ours, theirs) {
        (Value::Object(a), Value::Object(b)) => {
            for name in a
                .keys()
                .chain(b.keys().filter(|name| !a.contains_key(*name)))
            {
                let none = Value::String("(missing)".to_owned());
                let (a, b) = (a.get(name).unwrap_or(&none), b.get(name).unwrap_or(&none));
                differences(&format!("{at}.{name}"), a, b, out);
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (index, (a, b)) in a.iter().zip(b).enumerate() {
                differences(&format!("{at}[{index}]"), a, b, out);
            }
        }
        (Value::String(a), Value::String(b)) if a != b && a.contains('\n') && b.contains('\n') => {
            for (line, (a, b)) in a
                .lines()
                .zip(b.lines())
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .take(4)
            {
                out.push(format!("{at} line {line}\n  ours   {a}\n  theirs {b}"));
            }
            if a.lines().count() != b.lines().count() {
                out.push(format!(
                    "{at} has {} lines, theirs {}",
                    a.lines().count(),
                    b.lines().count()
                ));
            }
        }
        _ if ours != theirs => {
            let short = |value: &Value| value.to_string().chars().take(600).collect::<String>();
            out.push(format!(
                "{at}\n  ours   {}\n  theirs {}",
                short(ours),
                short(theirs)
            ));
        }
        _ => {}
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs VANISH_TEST_BROWSER"]
async fn the_tools_answer_as_the_typescript_server() {
    let pages = read("tests/fixtures/scenarios.json")["pages"].clone();
    let recorded = read("tests/fixtures/tools.json");
    let only = std::env::var("VANISH_ONLY").ok();
    let mut found = Vec::new();
    for scenario in recorded.as_array().unwrap() {
        let name = scenario["name"].as_str().unwrap();
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        let pages = pages.clone();
        let site = Site::new(move |asked| {
            let port = asked.headers["host"]
                .rsplit(':')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            let path = asked.path.split('?').next().unwrap();
            pages.get(path).map_or_else(
                || Reply::html("nothing here").status(404),
                |found| page(found, port),
            )
        })
        .await;
        let running = preview();
        let caller = caller("session-1");
        let port = site.port.to_string();
        let mut ours = Plain {
            port: port.clone(),
            tabs: BTreeMap::new(),
        };
        let mut theirs = Plain {
            port: scenario["port"].as_str().unwrap().to_owned(),
            tabs: BTreeMap::new(),
        };
        let mut tab = String::new();
        let mut tree = String::new();
        for (index, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
            let tool = step["tool"].as_str().unwrap();
            let input = step["input"]
                .to_string()
                .replace("{site}", &format!("127.0.0.1:{port}"))
                .replace("\"{port}\"", &port)
                .replace("{tab}", &tab);
            let input = REF.replace_all(&input, |wanted: &regex::Captures<'_>| {
                let line = Regex::new(&format!(r#""{}".*? \[ref=([^\]]+)\]"#, &wanted[2])).unwrap();
                let nth = wanted[1].parse::<usize>().unwrap() - 1;
                line.captures_iter(&tree).nth(nth).unwrap()[1].to_owned()
            });
            let mut answer = running
                .preview
                .tool(&caller, tool, serde_json::from_str(&input).unwrap())
                .await;
            if tool == "preview_snapshot"
                && let Some(ToolContent::Text(text)) = answer.content.get(1)
            {
                let page: Value = serde_json::from_str(text).unwrap();
                page["accessibilityTree"]
                    .as_str()
                    .unwrap()
                    .clone_into(&mut tree);
            }
            if let Some(opened) = answer
                .structured
                .as_ref()
                .and_then(|value| value["tabId"].as_str())
            {
                opened.clone_into(&mut tab);
            }
            let at = format!("{name} {}. {tool} {}", index + 1, step["input"]);
            if let Some(refused) = step.get("refused").and_then(Value::as_str) {
                let reason = refused
                    .split_once(": ")
                    .map_or(refused, |(_, reason)| reason);
                let ToolContent::Text(text) = &answer.content[0] else {
                    panic!("{at}")
                };
                if !answer.is_error || !text.contains(reason) {
                    found.push(format!("{at}\n  ours   {text}\n  theirs {refused}"));
                }
                continue;
            }
            // The recorded server gave up on this icon when the page was slow to say where it is.
            if tool == "preview_dialog"
                && step["structured"].get("toolIcon").is_none()
                && let Some(fields) = answer.structured.as_mut().and_then(Value::as_object_mut)
                && fields.shift_remove("toolIcon").is_some()
            {
                answer.content = vec![ToolContent::Text(json!(fields).to_string())];
            }
            let content: Value = answer
                .content
                .iter()
                .map(|part| match part {
                    ToolContent::Text(text) => json!(text),
                    ToolContent::Image(_) => json!({ "type": "image", "mimeType": "image/png" }),
                })
                .collect();
            let mine = json!({ "isError": answer.is_error, "content": content, "structured": answer.structured });
            let his = json!({ "isError": step["isError"], "content": step["content"], "structured": step["structured"] });
            differences(&at, &ours.value(&mine), &theirs.value(&his), &mut found);
        }
        // Longer than closing may take: this is about the answers.
        tokio::time::timeout(Duration::from_secs(40), running.preview.close())
            .await
            .unwrap();
    }
    assert!(
        found.is_empty(),
        "{} differences:\n{}",
        found.len(),
        found.join("\n")
    );
}
