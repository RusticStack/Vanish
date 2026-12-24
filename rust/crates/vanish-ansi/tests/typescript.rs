//! The fold must match what the TypeScript recorded (`tests/record/record.mjs`).

// A broken fixture should stop the test, also from its helpers.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::io::Read;

use serde_json::Value;
use vanish_ansi::{
    DARK_PALETTE, LIGHT_PALETTE, MAX_SPANS, TerminalOutput, TerminalScreen, plain_text, spans,
};

/// Records that differ on purpose, by name, with the reason.
const DIFFERENCES: &[(&str, &str)] = &[
    (
        "width spacing mark",
        "the TypeScript gives every Mark no width; unicode-width gives spacing marks (Mc) one column",
    ),
    (
        "width hangul jamo",
        "the TypeScript gives vowel and trailing jamo a column; unicode-width joins them to the syllable",
    ),
    (
        "width khmer beyyal",
        "unicode-width says three columns (held to two here), the TypeScript one",
    ),
];

fn load() -> Vec<Value> {
    let path = std::env::var("VANISH_ANSI_FIXTURE").unwrap_or_else(|_| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/terminal_output.jsonl.gz"
        )
        .to_owned()
    });
    let mut body = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut body)
        .unwrap();
    body.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

type Folded = (String, bool, String);

fn expected(value: &Value) -> Folded {
    (
        text(&value[0]).to_owned(),
        value[1].as_bool().unwrap(),
        text(&value[2]).to_owned(),
    )
}

fn viewer(output: &TerminalOutput) -> Folded {
    (
        output.text().to_owned(),
        output.truncated(),
        output.screen().resume_text(),
    )
}

fn server(screen: &TerminalScreen) -> Folded {
    let output = screen.format();
    (output.text, output.truncated, screen.resume_text())
}

/// Folds the chunks both ways and describes the first mismatch with `want`.
fn check<'a>(chunks: impl Iterator<Item = &'a str>, max: usize, want: &[Folded]) -> Option<String> {
    let mut output = TerminalOutput::with_tail_chars(max);
    let mut screen = TerminalScreen::with_tail_chars(max);
    let chunks: Vec<&str> = chunks.collect();
    for (step, chunk) in chunks.iter().enumerate() {
        output.append(chunk);
        screen.append(chunk);
        // One result is the final state; more are one per chunk.
        let want = match want {
            [last] if step + 1 == chunks.len() => Some(last),
            [_] => None,
            steps => steps.get(step),
        };
        let Some(want) = want else { continue };
        for (side, got) in [("viewer", viewer(&output)), ("server", server(&screen))] {
            if got != *want {
                return Some(mismatch(&format!("{side} step {step}"), &got, want));
            }
        }
    }
    None
}

fn mismatch(what: &str, got: &Folded, want: &Folded) -> String {
    let (part, got, want) = if got.0 != want.0 {
        ("text", &got.0, &want.0)
    } else if got.1 != want.1 {
        return format!("{what}: truncated is {} instead of {}", got.1, want.1);
    } else {
        ("resume text", &got.2, &want.2)
    };
    let same = got
        .chars()
        .zip(want.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let around = |s: &str| {
        s.chars()
            .skip(same.saturating_sub(30))
            .take(90)
            .collect::<String>()
    };
    format!(
        "{what}: {part} differs at char {same} (lengths {} and {})\n  got  {:?}\n  want {:?}",
        got.len(),
        want.len(),
        around(got),
        around(want),
    )
}

fn color(rgb: Option<[u8; 3]>) -> Value {
    rgb.map_or(Value::Null, |[r, g, b]| {
        format!("#{r:02x}{g:02x}{b:02x}").into()
    })
}

fn check_record(record: &Value) -> Option<String> {
    let max = || record["max"].as_u64().unwrap() as usize;
    match text(&record["kind"]) {
        "fold" => {
            let chunks = list(&record["chunks"]).iter().map(text);
            let want: Vec<Folded> = match record.get("steps") {
                Some(steps) => list(steps).iter().map(expected).collect(),
                None => vec![expected(&record["result"])],
            };
            check(chunks, max(), &want).map(|why| {
                format!(
                    "{why}\n  max {} input {:.600?}",
                    max(),
                    record["chunks"].to_string()
                )
            })
        }
        "splits" => {
            let characters: Vec<char> = text(&record["input"]).chars().collect();
            list(&record["bySplit"])
                .iter()
                .enumerate()
                .find_map(|(cut, index)| {
                    let head: String = characters[..cut].iter().collect();
                    let tail: String = characters[cut..].iter().collect();
                    let chunks = [head.as_str(), tail.as_str()]
                        .into_iter()
                        .chain(list(&record["after"]).iter().map(text));
                    let want = expected(&record["results"][index.as_u64().unwrap() as usize]);
                    check(chunks, max(), &[want]).map(|why| format!("cut at {cut}: {why}"))
                })
        }
        "spans" => {
            let palette = match text(&record["theme"]) {
                "dark" => &DARK_PALETTE,
                _ => &LIGHT_PALETTE,
            };
            let limit = record["maxSpans"]
                .as_u64()
                .map_or(MAX_SPANS, |n| n as usize);
            let got: Vec<Value> = spans(text(&record["text"]), limit)
                .iter()
                .map(|span| {
                    let style = span.pen.style(palette);
                    let attributes = [
                        (style.bold, "bold"),
                        (style.dim, "dim"),
                        (style.italic, "italic"),
                        (style.underline, "underline"),
                        (style.strike, "line-through"),
                    ];
                    let attributes: Vec<&str> = attributes
                        .iter()
                        .filter_map(|&(on, name)| on.then_some(name))
                        .collect();
                    serde_json::json!([
                        span.text,
                        color(style.color),
                        color(style.background),
                        attributes.join(" "),
                    ])
                })
                .collect();
            (got != list(&record["spans"])).then(|| {
                let at = got
                    .iter()
                    .zip(list(&record["spans"]))
                    .take_while(|(a, b)| a == b)
                    .count();
                format!(
                    "span {at}: got {:?} want {:?}",
                    got.get(at),
                    record["spans"].get(at)
                )
            })
        }
        "plain" => {
            let got = plain_text(text(&record["input"]));
            (got != text(&record["text"]))
                .then(|| format!("got {got:?} want {:?}", text(&record["text"])))
        }
        kind => panic!("unknown record {kind}"),
    }
}

#[test]
fn matches_the_typescript_fold() {
    let records = load();
    let mut failures = Vec::new();
    for record in &records {
        let name = text(&record["name"]);
        let listed = DIFFERENCES.iter().any(|(known, _)| *known == name);
        match check_record(record) {
            Some(why) if !listed => failures.push(format!("{name}: {why}")),
            None if listed => failures.push(format!("{name}: listed as different but matches")),
            _ => {}
        }
    }
    let shown: Vec<&String> = failures.iter().take(8).collect();
    assert!(
        failures.is_empty(),
        "{} of {} records differ:\n{}",
        failures.len(),
        records.len(),
        shown
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    );
    println!("{} records match", records.len());
}
