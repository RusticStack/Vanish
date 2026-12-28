//! Every case of `fixtures/codec.jsonl.gz`, recorded from the original's codecs.
//!
//! A line is `{"t": type, "i": input}`: with `"e"` the input is rejected, otherwise writing what
//! was read gives `"o"`, or the input itself when `"o"` is absent.

// Clippy allows these only inside test functions; the helpers here are test code too.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader};

use flate2::read::GzDecoder;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

type Codec = fn(&str) -> Result<String, serde_json::Error>;

fn round_trip<T: Serialize + DeserializeOwned>(input: &str) -> Result<String, serde_json::Error> {
    serde_json::to_string(&vanish_contracts::json::from_str::<T>(input)?)
}

macro_rules! registry {
    ($($name:ident,)+ ; $($nullable:ident,)*) => {
        fn codec(name: &str) -> Option<Codec> {
            match name {
                $(stringify!($name) => Some(round_trip::<vanish_contracts::$name>),)+
                $(stringify!($nullable) => Some(round_trip::<Option<vanish_contracts::$nullable>>),)*
                _ => None,
            }
        }
    };
}

include!("fixtures/registry.rs");

/// Settings and capabilities of Vanish that the original did not have, so its recordings lack them.
const ADDED: [&str; 3] = ["checkpointsEnabled", "messageModes", "protectThisPc"];

/// Thread groups were off in the original until the user turned them on. Here they are on, so
/// recorded settings that say nothing about them are read so.
const THREAD_GROUPS: &str = "threadGroupsEnabled";

fn turn_groups_on(input: &Value, expected: &mut Value) {
    match expected {
        Value::Object(members) => {
            for (key, member) in members {
                if key == THREAD_GROUPS && input[THREAD_GROUPS].is_null() {
                    *member = true.into();
                }
                turn_groups_on(&input[key], member);
            }
        }
        Value::Array(items) => {
            for (at, item) in items.iter_mut().enumerate() {
                turn_groups_on(&input[at], item);
            }
        }
        _ => {}
    }
}

/// Where two values first differ, as "path: wrote x, expected y".
fn first_difference(wrote: &Value, expected: &Value) -> Option<String> {
    if wrote == expected {
        return None;
    }
    let keys: Vec<String> = match (wrote, expected) {
        (Value::Object(a), Value::Object(b)) => a.keys().chain(b.keys()).cloned().collect(),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            (0..a.len()).map(|index| index.to_string()).collect()
        }
        _ => return Some(format!(": wrote {wrote}, expected {expected}")),
    };
    keys.into_iter().find_map(|key| {
        let member = |value: &Value| match value {
            Value::Array(items) => items.get(key.parse::<usize>().ok()?).cloned(),
            other => other.get(&key).cloned(),
        };
        match (member(wrote), member(expected)) {
            (Some(a), Some(b)) => first_difference(&a, &b).map(|rest| format!("/{key}{rest}")),
            (Some(_), None) if ADDED.contains(&key.as_str()) => None,
            (a, b) if a != b => {
                let show = |v: Option<Value>| v.map_or("nothing".to_owned(), |v| v.to_string());
                Some(format!("/{key}: wrote {}, expected {}", show(a), show(b)))
            }
            _ => None,
        }
    })
}

/// What differs from the original for one line, if anything.
fn check(codec: Codec, case: &Value) -> Option<String> {
    let input = case["i"].to_string();
    let written = codec(&input);
    if case.get("e").is_some() {
        return written
            .ok()
            .map(|output| format!("accepted {input} as {output}"));
    }
    let mut expected = case.get("o").unwrap_or(&case["i"]).clone();
    turn_groups_on(&case["i"], &mut expected);
    match written {
        Err(error) => Some(format!("rejected ({error}) {input}")),
        Ok(output) => {
            let read: Value = match serde_json::from_str(&output) {
                Ok(read) => read,
                Err(error) => return Some(format!("wrote invalid JSON {output}: {error}")),
            };
            if let Some(difference) = first_difference(&read, &expected) {
                return Some(format!("differs {difference} for {input}"));
            }
            settles(codec, &output)
        }
    }
}

/// What was written must be readable, and reading it again must change nothing. A
/// compact form does not carry the flag that asked for it, so the second write may be
/// the plain form; from then on the text stays the same.
fn settles(codec: Codec, output: &str) -> Option<String> {
    let again = match codec(output) {
        Ok(again) => again,
        Err(error) => return Some(format!("cannot read back {output}: {error}")),
    };
    match codec(&again) {
        Ok(third) if third == again => None,
        Ok(third) => Some(format!("{again} was rewritten as {third}")),
        Err(error) => Some(format!("cannot read back {again}: {error}")),
    }
}

fn run() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/codec.jsonl.gz");
    let file = std::fs::File::open(path).expect("fixtures exist");
    let mut failures = BTreeMap::<String, (usize, String)>::new();
    let mut cases = 0_usize;
    for line in BufReader::new(GzDecoder::new(file)).lines() {
        let line = line.expect("fixtures are readable");
        let case: Value = vanish_contracts::json::from_str(&line).expect("fixtures are JSON");
        let name = case["t"].as_str().expect("a case names its type");
        let codec = codec(name).unwrap_or_else(|| panic!("{name} is not in the registry"));
        cases += 1;
        if let Some(failure) = check(codec, &case) {
            failures.entry(name.to_owned()).or_insert((0, failure)).0 += 1;
        }
    }
    let count: usize = failures.values().map(|(count, _)| count).sum();
    let report: String = failures
        .iter()
        .map(|(name, (count, first))| format!("\n{name} ({count}): {first:.600}"))
        .collect();
    assert!(
        failures.is_empty(),
        "{count} of {cases} cases differ in {} types:{report}",
        failures.len()
    );
    println!("{cases} cases match");
}

#[test]
fn matches_the_recorded_codecs() {
    // Debug builds decode deeply nested records with large frames.
    std::thread::Builder::new()
        .stack_size(32 << 20)
        .spawn(run)
        .expect("a thread starts")
        .join()
        .expect("every case matches");
}
