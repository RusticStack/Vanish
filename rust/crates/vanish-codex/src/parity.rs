//! Pure functions against recorded answers for the same inputs (`tests/fixtures/functions`).

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

use crate::event::Decision;
use crate::models::{self, Configured};
use crate::{elicitation, skill, usage};

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn cases(value: &Value) -> &[Value] {
    let cases = value.as_array().unwrap();
    assert!(!cases.is_empty());
    cases
}

#[test]
fn elicitations() {
    let all = fixture(include_str!("../tests/fixtures/functions/elicitation.json"));
    for case in cases(&all) {
        let params = &case["params"];
        let (app_name, options) = elicitation::describe(params);
        assert_eq!(
            json!({ "appName": app_name, "options": options }),
            case["described"],
            "{params}"
        );
        assert_eq!(
            json!(elicitation::persistable_tool(params)),
            case["tool"],
            "{params}"
        );
        for (name, expected) in case["responses"].as_object().unwrap() {
            let decision: Decision = serde_json::from_value(json!(name)).unwrap();
            assert_eq!(
                &elicitation::response(params, decision),
                expected,
                "{name} {params}"
            );
        }
    }
}

/// Our windows with numbers written as in the recordings.
fn windows_json(windows: &[crate::event::UsageWindow]) -> Value {
    let mut value = serde_json::to_value(windows).unwrap();
    for window in value.as_array_mut().unwrap() {
        normalize(&mut window["usedPercent"]);
    }
    value
}

/// JavaScript writes `12.0` as `12`.
fn normalize(value: &mut Value) {
    if let Some(number) = value.as_f64()
        && number.fract() == 0.0
    {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "test percentages are small"
        )]
        let whole = number as i64;
        *value = whole.into();
    }
}

#[test]
fn usage_limits() {
    let all = fixture(include_str!("../tests/fixtures/functions/usage.json"));
    for case in cases(&all["snapshots"]) {
        let snapshot = &case["snapshot"];
        let read = usage::account_usage(&json!({ "rateLimits": snapshot }));
        assert_eq!(
            windows_json(&read.windows),
            case["limits"]["windows"],
            "{snapshot}"
        );
    }
    for case in cases(&all["responses"]) {
        let read = usage::account_usage(&case["response"]);
        assert_eq!(windows_json(&read.windows), case["limits"]["windows"]);
        let credits = read.reset_credits.map(|credits| {
            let mut value = json!({ "availableCount": credits.available_count });
            if let Some(next) = credits.next_expires_at {
                value["nextExpiresAt"] = next.into();
            }
            value
        });
        assert_eq!(json!(credits), case["limits"]["resetCredits"]);
    }
    for case in cases(&all["updates"]) {
        let (previous, update) = (&case["previous"], &case["update"]);
        assert_eq!(
            windows_json(&usage::changed_windows(update, previous)),
            case["changed"],
            "{previous} then {update}"
        );
        let mut merged = previous.clone();
        usage::merge(&mut merged, update);
        assert_eq!(merged, case["merged"], "{previous} then {update}");
    }
}

#[test]
fn reset_times_in_error_messages() {
    let all = fixture(include_str!("../tests/fixtures/functions/reset_text.json"));
    for case in cases(&all) {
        let message = case["message"].as_str().unwrap();
        let failed_at: Timestamp = case["failedAt"].as_str().unwrap().parse().unwrap();
        let zone = TimeZone::get(case["zone"].as_str().unwrap()).unwrap();
        assert_eq!(
            json!(usage::message_reset_at(message, failed_at, &zone)),
            case["resetAt"],
            "{message}"
        );
    }
}

#[test]
fn model_list() {
    let all = fixture(include_str!("../tests/fixtures/functions/models.json"));
    let configured = Configured {
        daybreak: Some(false),
        ..Configured::default()
    };
    for case in cases(&all) {
        let listed = case["list"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                let mut full = json!({
                    "additionalSpeedTiers": [], "serviceTiers": [], "inputModalities": [],
                    "supportsPersonality": false,
                });
                for (key, value) in entry.as_object().unwrap() {
                    full[key] = value.clone();
                }
                serde_json::from_value(full).unwrap()
            })
            .collect();
        assert_eq!(json!(models::map(listed, &configured)), case["models"]);
    }
}

#[test]
fn quoted_skills_stay_text() {
    let is_skill = |name: &str| matches!(name, "review" | "tools:ship");
    let quote = |text: &str| skill::quote_skills(text, is_skill);
    assert_eq!(
        quote("run `$review`, €review: or $tools:ship."),
        "run `$\u{2060}review`, €\u{2060}review: or $\u{2060}tools:ship."
    );
    for plain in ["echo $HOME/$file", "$20 for $reviewers", "$"] {
        assert_eq!(quote(plain), plain);
    }
}

#[test]
fn skill_mentions() {
    let all = fixture(include_str!("../tests/fixtures/functions/mentions.json"));
    for case in cases(&all) {
        let input = case["input"].as_str().unwrap();
        assert_eq!(json!(skill::mentions(input)), case["output"], "{input}");
    }
}
