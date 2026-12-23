//! Stands in for `gh` in tests. Each call is appended to `$FAKE_GH_DIR/calls.jsonl` and answered
//! from that folder: `routes.json` holds hand-written answers matched by substrings,
//! `recorded.jsonl` holds answers of the real `gh` matched exactly. With `FAKE_GH_REAL` set
//! that program is run instead and its public answers are recorded.

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use serde_json::{Map, Value, json};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut stdin = Vec::new();
    if args.iter().any(|arg| arg == "--input") && std::io::stdin().read_to_end(&mut stdin).is_err()
    {
        return ExitCode::from(9);
    }
    let stdin = String::from_utf8_lossy(&stdin).into_owned();
    let Some(dir) = env::var_os("FAKE_GH_DIR") else {
        return ExitCode::from(9);
    };
    let dir = Path::new(&dir);
    append(
        &dir.join("calls.jsonl"),
        &json!({ "args": args, "stdin": stdin }),
    );
    if let Some(real) = env::var_os("FAKE_GH_REAL") {
        return record(dir, Path::new(&real), &args, &stdin);
    }
    let recorded = fs::read_to_string(dir.join("recorded.jsonl")).unwrap_or_default();
    let found = recorded
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|held| held["args"] == json!(args) && held["stdin"] == json!(stdin));
    if let Some(held) = found {
        print!("{}", held["stdout"].as_str().unwrap_or_default());
        eprint!("{}", held["stderr"].as_str().unwrap_or_default());
        return exit(held["exit"].as_u64().unwrap_or(1));
    }
    if args.first().is_some_and(|arg| arg == "config") {
        println!("octocat");
        return ExitCode::SUCCESS;
    }
    let routes: Vec<Value> = fs::read_to_string(dir.join("routes.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let asked = format!("{}\n{stdin}", args.join(" "));
    let holds = |route: &Value, key: &str, wanted: bool| {
        route[key]
            .as_array()
            .into_iter()
            .flatten()
            .all(|part| asked.contains(part.as_str().unwrap_or_default()) == wanted)
    };
    let Some(route) = routes
        .iter()
        .find(|route| holds(route, "when", true) && holds(route, "unless", false))
    else {
        eprintln!("fake gh: no route for {asked}");
        return ExitCode::from(9);
    };
    let status = route["status"].as_u64().unwrap_or(200);
    if status == 0 {
        eprintln!("{}", route["stderr"].as_str().unwrap_or_default());
        return exit(route["exit"].as_u64().unwrap_or(1));
    }
    let mut body = route["body"].clone();
    if route["batch"] == json!(true) {
        body = json!({ "data": batched(&body["data"], &stdin) });
    }
    let failed = body.get("errors").is_some();
    let body = body
        .as_str()
        .map_or_else(|| body.to_string(), str::to_owned);
    let mut out = format!("HTTP/2.0 {status} X\r\n");
    for (name, value) in route["headers"].as_object().into_iter().flatten() {
        out.push_str(&format!(
            "{name}: {}\r\n",
            value.as_str().unwrap_or_default()
        ));
    }
    out.push_str("\r\n");
    if status != 304 {
        out.push_str(&body);
    }
    print!("{out}");
    if status >= 300 {
        eprintln!("gh: HTTP {status}");
    }
    exit(
        route["exit"]
            .as_u64()
            .unwrap_or(u64::from(status >= 300 || failed)),
    )
}

fn exit(code: u64) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// The same answer for every alias `_<i>_` of a batched document.
fn batched(data: &Value, stdin: &str) -> Value {
    let mut out = Map::new();
    for index in 0.. {
        if !stdin.contains(&format!("_{index}_")) {
            break;
        }
        for (name, value) in data.as_object().into_iter().flatten() {
            out.insert(format!("_{index}_{name}"), value.clone());
        }
    }
    Value::Object(out)
}

fn append(path: &Path, line: &Value) {
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        // One write, so calls running at once do not interleave.
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

/// Runs the real `gh` and keeps its answer, without anything about the signed-in account.
fn record(dir: &Path, real: &Path, args: &[String], stdin: &str) -> ExitCode {
    let child = Command::new(real)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut pipe) = child.stdin.take() {
                pipe.write_all(stdin.as_bytes())?;
            }
            child.wait_with_output()
        });
    let Ok(output) = child else {
        return ExitCode::from(9);
    };
    let _ = std::io::stdout().write_all(&output.stdout);
    let _ = std::io::stderr().write_all(&output.stderr);
    let login = Command::new(real)
        .args(["config", "get", "user", "--host", "github.com"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let scrub = |text: &[u8]| {
        let text = String::from_utf8_lossy(text);
        if login.is_empty() {
            text.into_owned()
        } else {
            text.replace(&login, "octocat")
        }
    };
    let mut stdout = scrub(&output.stdout);
    if let Some((head, body)) = stdout
        .split_once("\r\n\r\n")
        .or_else(|| stdout.split_once("\n\n"))
    {
        let kept = ["http/", "etag:", "link:", "date:", "x-ratelimit-"];
        let head: Vec<&str> = head
            .lines()
            .filter(|line| {
                let line = line.to_ascii_lowercase();
                kept.iter().any(|name| line.starts_with(name))
            })
            .collect();
        // The signed-in user's profile is not public data of the repository.
        let body = if args.iter().any(|arg| arg == "user") {
            json!({ "login": "octocat", "id": 1 }).to_string()
        } else {
            body.to_owned()
        };
        stdout = format!("{}\r\n\r\n{body}", head.join("\r\n"));
    }
    let code = output.status.code().unwrap_or(1);
    append(
        &dir.join("recorded.jsonl"),
        &json!({
            "args": args, "stdin": stdin, "stdout": stdout,
            "stderr": scrub(&output.stderr), "exit": code,
        }),
    );
    exit(u64::try_from(code).unwrap_or(1))
}
