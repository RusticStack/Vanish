//! Lists and searches a folder and writes the results, times and memory as JSON:
//! `cargo run --release --example measure_workspace -- <folder> <queries.json> <out.json>`.
//! `queries.json` is `{"search":[[text, kind]],"content":[[text, flags c/w/r]]}`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[path = "../tests/common/mod.rs"]
mod common;
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};
use vanish_workspace::entries::Workspaces;
use vanish_workspace::types::{Cancel, ContentQuery, EntryKind};

fn process() -> Value {
    let script = format!(
        "$p = Get-Process -Id {}; '{{\"rss\":' + [int]($p.WorkingSet64/1MB) + ',\"peak\":' + [int]($p.PeakWorkingSet64/1MB) + ',\"cpu\":' + [int]$p.TotalProcessorTime.TotalMilliseconds + '}}'",
        std::process::id()
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (cwd, queries, out) = (&args[1], &args[2], &args[3]);
    let queries: Value = serde_json::from_slice(&std::fs::read(queries).unwrap()).unwrap();
    let start = process();
    let w = Workspaces::new(common::git(), "");
    let t = Instant::now();
    let listed = w.list(cwd, None).unwrap();
    let first_list = ms(t);
    let after_list = process();
    let t = Instant::now();
    w.list(cwd, None).unwrap();
    let next_list = ms(t);
    let mut search = Map::new();
    let mut search_total = 0.0;
    let searches = queries["search"].as_array().unwrap();
    for q in searches {
        let text = q[0].as_str().unwrap();
        let kind = match q[1].as_str() {
            Some("file") => Some(EntryKind::File),
            Some("directory") => Some(EntryKind::Directory),
            _ => None,
        };
        let t = Instant::now();
        let found = w.search(cwd, text, 20, kind, false).unwrap();
        search_total += ms(t);
        search.insert(
            format!("{text}|{}", q[1].as_str().unwrap_or("")),
            json!(found.entries.iter().map(|e| &e.path).collect::<Vec<_>>()),
        );
    }
    let mut content = Map::new();
    let contents = queries["content"].as_array().unwrap();
    let mut totals = [0.0, 0.0];
    let mut slowest = [0.0_f64, 0.0];
    let mut each = Vec::new();
    for (pass, total) in totals.iter_mut().enumerate() {
        for q in contents {
            let (text, flags) = (q[0].as_str().unwrap(), q[1].as_str().unwrap());
            let query = ContentQuery {
                query: text.to_owned(),
                limit: 500,
                case_sensitive: flags.contains('c'),
                whole_word: flags.contains('w'),
                use_regex: flags.contains('r'),
            };
            let t = Instant::now();
            let (found, _) = w
                .search_contents(cwd, &query, None, &Cancel::default())
                .unwrap();
            let took = ms(t);
            *total += took;
            each.push(took.round());
            slowest[pass] = slowest[pass].max(took);
            let matches: Vec<_> = found
                .matches
                .iter()
                .map(|m| {
                    let ranges: Vec<_> = m.match_ranges.iter().map(|r| [r.start, r.end]).collect();
                    json!([m.path, m.line_number, ranges])
                })
                .collect();
            content.insert(
                format!("{text}|{flags}"),
                json!({"truncated": found.truncated, "matches": matches}),
            );
        }
        // Let the background reader finish before the second pass.
        std::thread::sleep(Duration::from_secs(20));
    }
    let end = process();
    // What measuring costs on its own.
    let a = process();
    let b = process();
    let probe = b["cpu"].as_i64().unwrap() - a["cpu"].as_i64().unwrap();
    std::thread::sleep(Duration::from_secs(5));
    let c = process();
    let idle = c["cpu"].as_i64().unwrap() - b["cpu"].as_i64().unwrap() - probe;
    let report = json!({
        "timings": {"firstList": first_list, "nextList": next_list, "searchAverage": search_total / searches.len() as f64, "contentFirst": totals[0] / contents.len() as f64, "contentSlowestFirst": slowest[0], "contentAverage": totals[1] / contents.len() as f64, "contentSlowest": slowest[1], "contentEach": each, "idleCpuMsPer5s": idle},
        "rss": {"start": start["rss"], "listed": after_list["rss"], "end": end["rss"], "peak": end["peak"]},
        "list": {"truncated": listed.truncated, "entries": listed.entries.iter().map(|e| json!([e.path, if e.kind == EntryKind::File { "file" } else { "directory" }])).collect::<Vec<_>>()},
        "search": search, "content": content,
    });
    std::fs::write(out, serde_json::to_vec(&report).unwrap()).unwrap();
}
