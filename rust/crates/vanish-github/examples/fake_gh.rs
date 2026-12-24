//! Stands in for `gh api` in tests, with what is in `$FAKE_GH_DIR`: `routes.json` is a list of
//! answers, the first whose `when` texts all occur in the call being taken, and `world.json` holds
//! the pull requests a batched query asks about. Each call is appended to `calls.jsonl`. An answer
//! with `file` is that file of the folder, from the byte asked for.

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

use serde_json::{Map, Value, json};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(dir) = env::var_os("FAKE_GH_DIR") else {
        return ExitCode::from(9);
    };
    let dir = Path::new(&dir);
    let mut body = String::new();
    if args.iter().any(|arg| arg == "--input")
        && std::io::stdin().read_to_string(&mut body).is_err()
    {
        return ExitCode::from(9);
    }
    let call = format!("{} {body}", args.join(" "));
    if let Ok(mut log) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"))
    {
        // One write, so calls running at once do not interleave.
        let line = format!("{}\n", json!(call));
        let _ = log.write_all(line.as_bytes());
    }
    let read = |name: &str| -> Value {
        fs::read_to_string(dir.join(name))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    };

    let routes = read("routes.json");
    let route = routes.as_array().into_iter().flatten().find(|route| {
        route["when"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|part| part.as_str().is_some_and(|part| call.contains(part)))
    });
    if let Some(route) = route {
        if let Some(code) = route["exit"].as_u64() {
            eprintln!("{}", route["stderr"].as_str().unwrap_or_default());
            return ExitCode::from(u8::try_from(code).unwrap_or(9));
        }
        if let Some(name) = route["file"].as_str() {
            return file(&dir.join(name), &args);
        }
        let status = route["status"].as_u64().unwrap_or(200);
        return answer(status, &route["headers"], &route["body"]);
    }
    let asked: Value = serde_json::from_str(&body).unwrap_or_default();
    if asked["variables"].get("h0").is_some() {
        let world = read("world.json");
        return answer(200, &Value::Null, &heads(&world, &asked["variables"]));
    }
    if asked["variables"].get("o0").is_some() {
        let world = read("world.json");
        return answer(200, &Value::Null, &batch(&world, &asked["variables"]));
    }
    eprintln!("fake gh: nothing answers {call}");
    ExitCode::from(9)
}

fn file(path: &Path, args: &[String]) -> ExitCode {
    let Ok(bytes) = fs::read(path) else {
        return ExitCode::from(9);
    };
    let from = args.iter().find_map(|arg| {
        let from = arg.strip_prefix("range: bytes=")?.strip_suffix('-')?;
        from.parse::<usize>().ok()
    });
    let status = if from.is_some() { 206 } else { 200 };
    let mut out = format!("HTTP/2.0 {status} Fake\r\n\r\n").into_bytes();
    out.extend_from_slice(bytes.get(from.unwrap_or_default()..).unwrap_or_default());
    // Refused when the reader has gone away.
    match std::io::stdout().write_all(&out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// The pull requests of several head branch names.
fn heads(world: &Value, variables: &Value) -> Value {
    let mut data = Map::new();
    for i in 0.. {
        let Some(owner) = variables[format!("o{i}")].as_str() else {
            break;
        };
        let name = variables[format!("n{i}")].as_str().unwrap_or_default();
        let repository = &world["repositories"][format!("{owner}/{name}")];
        let nodes: Vec<&Value> = repository
            .as_object()
            .into_iter()
            .flat_map(Map::values)
            .filter(|pull| pull["headRefName"] == variables[format!("h{i}")])
            .collect();
        data.insert(
            format!("b{i}"),
            json!({ "pullRequests": { "nodes": nodes } }),
        );
    }
    json!({ "data": data })
}

fn batch(world: &Value, variables: &Value) -> Value {
    let mut data = Map::new();
    let mut errors = Vec::new();
    data.insert("viewer".into(), json!({ "login": world["viewer"] }));
    for i in 0.. {
        let Some(owner) = variables[format!("o{i}")].as_str() else {
            break;
        };
        let name = variables[format!("n{i}")].as_str().unwrap_or_default();
        let number = variables[format!("p{i}")].as_u64().unwrap_or_default();
        let alias = format!("r{i}");
        let repository = &world["repositories"][format!("{owner}/{name}")];
        if repository.is_null() {
            errors.push(json!({
                "type": "NOT_FOUND",
                "path": [alias],
                "message": format!("Could not resolve to a Repository with the name '{owner}/{name}'."),
            }));
            data.insert(alias, Value::Null);
            continue;
        }
        let pull = &repository[number.to_string()];
        if pull.is_null() {
            errors.push(json!({
                "type": "NOT_FOUND",
                "path": [alias, "pullRequest"],
                "message": format!("Could not resolve to a PullRequest with the number of {number}."),
            }));
        }
        data.insert(alias, json!({ "pullRequest": pull }));
    }
    if errors.is_empty() {
        json!({ "data": data })
    } else {
        json!({ "data": data, "errors": errors })
    }
}

/// What `gh api --include` prints, and the status it exits with.
fn answer(status: u64, headers: &Value, body: &Value) -> ExitCode {
    let mut out = format!("HTTP/2.0 {status} Fake\r\n");
    for (name, value) in headers.as_object().into_iter().flatten() {
        out.push_str(&format!(
            "{name}: {}\r\n",
            value.as_str().unwrap_or_default()
        ));
    }
    out.push_str("\r\n");
    if !body.is_null() {
        out.push_str(&body.to_string());
    }
    if std::io::stdout().write_all(out.as_bytes()).is_err() {
        return ExitCode::from(9);
    }
    if status >= 300 || body.get("errors").is_some() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
