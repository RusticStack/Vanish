//! Against what the TypeScript server does, recorded by `fixtures/record.mjs`.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use indexmap::IndexMap;
use jiff::Timestamp;
use serde_json::Value;
use vanish_contracts as wire;
use vanish_workflows::hook::template::render;
use vanish_workflows::hook::{self, Request, filter};
use vanish_workflows::schedule::{self, When};
use vanish_workflows::time;

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let recorded = std::fs::read_to_string(path).unwrap();
    serde_json::from_str(&vanish_recordings::renamed(&recorded)).unwrap()
}

fn when(schedule: &Value) -> When {
    let schedule: wire::ScheduledTaskSchedule = serde_json::from_value(schedule.clone()).unwrap();
    When::from(&schedule)
}

fn at(value: &Value) -> Timestamp {
    time::parse(value.as_str().unwrap()).unwrap()
}

fn text(at: Option<Timestamp>) -> Value {
    at.map_or(Value::Null, |at| Value::String(time::iso(at)))
}

fn items(value: &Value) -> &Vec<Value> {
    value.as_array().unwrap()
}

#[test]
fn times_of_day_follow_the_original_across_clock_changes() {
    let fixture = fixture("schedule.json");
    let froms: Vec<Timestamp> = items(&fixture["froms"]).iter().map(at).collect();
    let mut wrong = Vec::new();
    let mut compared = 0;
    for case in items(&fixture["calendar"]) {
        let zone = case["zone"].as_str().unwrap();
        let when = when(&case["schedule"]);
        for (i, from) in froms.iter().enumerate() {
            let from = from.in_tz(zone).unwrap();
            for (name, got) in [
                ("next", text(schedule::next_run(&when, &from, None))),
                ("slot", text(schedule::current_slot(&when, &from))),
            ] {
                compared += 1;
                if got != case[name][i] {
                    wrong.push(format!(
                        "{zone} {} from {from}: {name} is {got}, was {}",
                        case["schedule"], case[name][i]
                    ));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {compared} differ:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(30)].join("\n")
    );
}

#[test]
fn intervals_missed_times_and_sameness_follow_the_original() {
    let fixture = fixture("schedule.json");
    for case in items(&fixture["spans"]) {
        let when = when(&case["schedule"]);
        let from = at(&case["from"]).in_tz("UTC").unwrap();
        let due = Some(at(&case["due"]));
        assert_eq!(
            text(schedule::next_run(&when, &from, due)),
            case["next"],
            "{case}"
        );
        assert_eq!(
            text(schedule::next_run(&when, &from, None)),
            case["first"],
            "{case}"
        );
    }
    let nine = When::FixedTime {
        time_of_day: "09:00".to_owned(),
        weekdays: Vec::new(),
    };
    for case in items(&fixture["missed"]) {
        let missed = schedule::is_missed(&nine, at(&case["due"]), at(&case["now"]));
        assert_eq!(Value::Bool(missed), case["missed"], "{case}");
    }
    for case in items(&fixture["timesOfDay"]) {
        let parsed = schedule::parse_time_of_day(case["text"].as_str().unwrap());
        let parsed = parsed.map_or(
            Value::Null,
            |(hour, minute)| serde_json::json!({ "hour": hour, "minute": minute }),
        );
        assert_eq!(parsed, case["parsed"], "{case}");
    }
    for case in items(&fixture["same"]) {
        let same = schedule::same(&when(&case["a"]), &when(&case["b"]));
        assert_eq!(Value::Bool(same), case["same"], "{case}");
    }
}

fn request(value: &Value) -> Request {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn webhook_prompts_and_filters_follow_the_original() {
    let fixture = fixture("webhook.json");
    for case in items(&fixture["rendered"]) {
        let rendered = render(
            case["template"].as_str().unwrap(),
            &request(&case["request"]),
            "id",
            case["raw"].as_bool().unwrap(),
        );
        let template = &case["template"];
        assert_eq!(
            rendered.prompt,
            case["prompt"].as_str().unwrap(),
            "{template}"
        );
        assert_eq!(
            serde_json::json!(rendered.missing),
            case["missing"],
            "{template}"
        );
    }
    let asked = request(&fixture["request"]);
    let mut wrong = Vec::new();
    for case in items(&fixture["filtered"]) {
        let filters: Vec<wire::ScheduledTaskWebhookFilter> =
            serde_json::from_value(case["filters"].clone()).unwrap();
        let failed = serde_json::json!(filter::failed(&filters, &asked));
        if failed != case["failed"] {
            wrong.push(format!(
                "{}: {failed}, was {}",
                case["filters"], case["failed"]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn signatures_are_accepted_exactly_as_by_the_original() {
    for case in items(&fixture("webhook.json")["signatures"]) {
        let signature: wire::ScheduledTaskWebhookSignature =
            serde_json::from_value(case["signature"].clone()).unwrap();
        let headers: IndexMap<String, String> =
            serde_json::from_value(case["headers"].clone()).unwrap();
        let accepted = hook::verify_signature(
            &signature,
            case["secret"].as_str().unwrap(),
            &headers,
            case["body"].as_str().unwrap().as_bytes(),
        );
        assert_eq!(Value::Bool(accepted), case["accepted"], "{case}");
    }
}
