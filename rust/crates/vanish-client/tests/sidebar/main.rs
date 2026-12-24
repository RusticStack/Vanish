//! Runs the sidebar's logic and the TypeScript it comes from on the same random servers, and
//! compares what they list, offer, find and send. Skipped without Node or the web app.
//!
//! `VANISH_TS_SERVER` names the TypeScript server when the crate is not beside it, as for the other
//! crates; the web app lies beside that. `VANISH_SIDEBAR_CASES` and `VANISH_SIDEBAR_SEED` choose how
//! many cases run and from which seed.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step fails the test"
)]

mod answer;
mod case;
mod measure;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use case::Case;

const WORKERS: u64 = 3;

fn web_app() -> Option<PathBuf> {
    let server = std::env::var_os("VANISH_TS_SERVER").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/server"),
        PathBuf::from,
    );
    let web = server.parent()?.join("web");
    let has_node = || Command::new("node").arg("--version").output().is_ok();
    (web.join("node_modules").exists() && has_node()).then_some(web)
}

fn number(name: &str, default: u64) -> u64 {
    let set = std::env::var(name).ok();
    set.map_or(default, |value| value.parse().unwrap())
}

/// Every place where two values differ, with the way there.
fn differences(at: &str, ours: &Value, theirs: &Value, found: &mut Vec<(String, String)>) {
    match (ours, theirs) {
        (Value::Object(left), Value::Object(right)) => {
            let names = left
                .keys()
                .chain(right.keys().filter(|name| !left.contains_key(*name)));
            for name in names {
                let side = |side: &serde_json::Map<String, Value>| {
                    side.get(name).cloned().unwrap_or(Value::Null)
                };
                differences(&format!("{at}.{name}"), &side(left), &side(right), found);
            }
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => {
            for (place, (left, right)) in left.iter().zip(right).enumerate() {
                differences(&format!("{at}[{place}]"), left, right, found);
            }
        }
        _ if ours == theirs => {}
        _ => found.push((at.to_owned(), format!("ours {ours}\n  theirs {theirs}"))),
    }
}

/// A way without the places in lists, to count differences of one kind.
fn kind(at: &str) -> String {
    let mut kind = String::new();
    let mut is_place = false;
    for letter in at.chars() {
        match letter {
            '[' => is_place = true,
            ']' => is_place = false,
            _ if !is_place => kind.push(letter),
            _ => {}
        }
    }
    kind
}

struct Report {
    cases: u64,
    /// Per kind of difference: how many, and the first one.
    different: BTreeMap<String, (u64, String)>,
}

fn compare(script: &Path, web: &Path, first: u64, count: u64) -> Report {
    let mut node = Command::new("node")
        .args(["--import", "./loader.mjs", "evaluate.mjs"])
        .args([first, count].map(|value| value.to_string()))
        .current_dir(script)
        .env("VANISH_TS_WEB", web)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut report = Report {
        cases: 0,
        different: BTreeMap::new(),
    };
    for line in BufReader::new(node.stdout.take().unwrap()).lines() {
        // The branches that the web app makes carry its own name.
        let line = line.unwrap().replace("\"t3/", "\"vanish/");
        let theirs: Value = serde_json::from_str(&line).unwrap();
        let case = Case::read(&theirs);
        let mut found = Vec::new();
        if let Some(early) = answer::changed_early(&case) {
            found.push(("changes_at".to_owned(), early));
        }
        for (part, ours) in answer::all(&case) {
            differences(part, &ours, &theirs[part], &mut found);
        }
        for (at, difference) in found {
            let first = || format!("seed {}: {at}\n  {difference}", case.seed);
            let known = report.different.entry(kind(&at));
            known.or_insert_with(|| (0, first())).0 += 1;
        }
        report.cases += 1;
    }
    assert!(node.wait().unwrap().success(), "the original failed");
    report
}

#[test]
fn the_sidebar_agrees_with_the_original() {
    let Some(web) = web_app() else {
        assert!(
            std::env::var_os("VANISH_TS_SERVER").is_none(),
            "VANISH_TS_SERVER is set but the web app beside it cannot run"
        );
        eprintln!("skipped: the TypeScript code is not available");
        return;
    };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sidebar/original");
    let first = number("VANISH_SIDEBAR_SEED", 1);
    let each = number("VANISH_SIDEBAR_CASES", 600).div_ceil(WORKERS);
    let reports: Vec<Report> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS)
            .map(|worker| {
                let (script, web) = (&script, &web);
                scope.spawn(move || compare(script, web, first + worker * each, each))
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });
    let mut different: BTreeMap<String, (u64, String)> = BTreeMap::new();
    let mut cases = 0;
    for report in reports {
        cases += report.cases;
        for (kind, (count, example)) in report.different {
            different.entry(kind).or_insert((0, example)).0 += count;
        }
    }
    let last = first + each * WORKERS - 1;
    eprintln!("compared {cases} cases, seeds {first} to {last}");
    let differences: Vec<String> = different
        .iter()
        .map(|(kind, (count, example))| format!("{count} x {kind}\n  {example}"))
        .collect();
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
