use std::sync::Arc;

use jiff::tz::TimeZone;
use serde_json::{Value, json};
use vanish_contracts::{ServerConfig, UsageProviderKind, UsageSummary};

use super::*;
use crate::panel::limits::Tone;
use crate::{ChatList, ConnectionStatus, Phase, ServerKey, ServerSnapshot};

const CONFIG: &str = include_str!("../../tests/fixtures/server-config.json");

fn at(time: &str) -> i64 {
    window::millis(time).unwrap()
}

fn august() -> Window {
    Window::last(31, at("2026-08-31T12:00:00Z"), TimeZone::UTC)
}

fn bucket(change: Value) -> Value {
    let mut bucket = json!({
        "day": "2026-08-07",
        "provider": "claude",
        "model": "claude-fable-5",
        "totals": {
            "uncachedInputTokens": 100,
            "cachedInputTokens": 1000,
            "cacheCreationTokens": 10,
            "outputTokens": 50,
            "reasoningTokens": 20,
        },
        "costUsd": 10,
        "cacheSavingsUsd": 2,
        "costSource": "modelPriced",
        "pricedCachedInputTokens": 1000,
        "records": 5,
        "unpricedRecords": 0,
        "unpricedTokens": 0,
        "sessions": 1,
    });
    bucket
        .as_object_mut()
        .unwrap()
        .extend(change.as_object().unwrap().clone());
    bucket
}

fn source(provider: &str, host: &str, path: &str, change: Value) -> Value {
    let mut source = json!({
        "fingerprint": { "hostId": host, "provider": provider, "resolvedHomePath": path, "volumeId": "1:2" },
        "status": "ok",
        "scannedFiles": 1,
        "skippedFiles": 0,
        "malformedRecords": 0,
        "distinctSessions": 3,
        "message": null,
    });
    for (key, value) in change.as_object().unwrap() {
        if key == "volumeId" {
            source["fingerprint"][key] = value.clone();
        } else {
            source[key] = value.clone();
        }
    }
    source
}

fn summary(read_at: &str, buckets: Vec<Value>, sources: Vec<Value>) -> UsageSummary {
    serde_json::from_value(json!({
        "contractVersion": 6,
        "readAt": read_at,
        "timeZone": "UTC",
        "sinceDay": "2026-08-01",
        "untilDay": "2026-08-31",
        "buckets": buckets,
        "sources": sources,
        "pricing": { "status": "fresh", "source": "list", "fetchedAt": null, "knownModels": 3 },
        "scanDurationMs": 5,
    }))
    .unwrap()
}

fn reading(server: &str, summary: UsageSummary) -> Reading {
    Reading {
        server: ServerKey::new(server),
        label: server.to_owned(),
        phase: Phase::Connected,
        config: None,
        summary: Some(Arc::new(summary)),
        asking: false,
        error: None,
    }
}

fn shown(readings: &[Reading]) -> Report {
    report(readings, &august(), &Shown::default())
}

const EARLY: &str = "2026-08-07T00:00:00.000Z";
const LATE: &str = "2026-08-07T01:00:00.000Z";
const HOME: &str = "/home/sam/.claude/projects";

#[test]
fn a_folder_two_servers_read_counts_once_and_the_newer_reading_wins() {
    let own = |cost: f64| vec![bucket(json!({ "costUsd": cost, "sourcePath": HOME }))];
    let one = summary(
        EARLY,
        own(10.0),
        vec![source("claude", "a", HOME, json!({}))],
    );
    let two = summary(
        LATE,
        own(12.0),
        vec![source(
            "claude",
            "a",
            HOME,
            json!({ "distinctSessions": 4 }),
        )],
    );
    let report = shown(&[reading("desk", one), reading("laptop", two)]);
    assert_eq!(report.totals.cost, 12.0);
    assert_eq!(report.totals.sessions, 4);
    assert_eq!(report.accounts.len(), 1);
    let note = format!("Counted once across servers sharing a transcript folder: desk: {HOME}");
    assert_eq!(report.notes, [note]);
}

#[test]
fn the_same_path_on_another_disk_is_another_folder() {
    let of = |host, volume| {
        let source = source("claude", host, HOME, json!({ "volumeId": volume }));
        summary(
            EARLY,
            vec![bucket(json!({ "sourcePath": HOME }))],
            vec![source],
        )
    };
    let report = shown(&[
        reading("a", of("box", "1:1")),
        reading("b", of("box", "2:2")),
    ]);
    assert_eq!(report.totals.cost, 20.0);
    assert_eq!(report.accounts.len(), 2);
}

#[test]
fn a_whole_reading_beats_a_newer_partial_one_which_adds_only_new_cells() {
    let source = |status| vec![source("claude", "a", HOME, json!({ "status": status }))];
    let whole = summary(EARLY, vec![bucket(json!({}))], source("ok"));
    let newer = vec![
        bucket(json!({ "costUsd": 99 })),
        bucket(json!({ "day": "2026-08-08", "costUsd": 5 })),
    ];
    let partial = summary(LATE, newer, source("partial"));
    let report = shown(&[reading("desk", whole), reading("laptop", partial)]);
    assert_eq!(report.totals.cost, 15.0);
    assert_eq!(report.periods[6].cost, [10.0]);
    assert_eq!(report.periods[7].cost, [5.0]);
}

#[test]
fn an_older_server_is_named_and_not_counted() {
    let mut old = summary(
        EARLY,
        vec![bucket(json!({}))],
        vec![source("claude", "a", HOME, json!({}))],
    );
    old.contract_version = 3.0;
    let report = shown(&[reading("old", old)]);
    assert_eq!(report.standing, Standing::Failed);
    assert_eq!(report.servers[0].status, "Update required");
    assert_eq!(
        report.notes,
        ["This server runs an older version of Vanish. Update it to include its usage."]
    );
}

#[test]
fn a_missing_price_is_not_a_saving_of_nothing() {
    let sources = || vec![source("claude", "a", HOME, json!({}))];
    let none = json!({
        "costSource": "unpriced", "unpricedRecords": 5, "unpricedTokens": 1160,
        "pricedCachedInputTokens": 0, "costUsd": 0, "cacheSavingsUsd": 0,
    });
    let report = shown(&[reading(
        "a",
        summary(EARLY, vec![bucket(none.clone())], sources()),
    )]);
    assert_eq!(report.totals.savings, Savings::Unavailable);
    assert_eq!(report.models[0].cost, None);
    assert_eq!(report.models[0].unpriced_tokens, 1160.0);
    let mut other = none;
    other["model"] = json!("local");
    let both = summary(EARLY, vec![bucket(json!({})), bucket(other)], sources());
    let report = shown(&[reading("a", both)]);
    assert_eq!(report.totals.savings, Savings::Partial);
    assert_eq!(report.models.len(), 2);
    assert_eq!(report.models[0].model, "claude-fable-5");
}

#[test]
fn hidden_providers_and_unpicked_servers_do_not_count() {
    let buckets = vec![
        bucket(json!({ "sourcePath": HOME })),
        bucket(
            json!({ "provider": "codex", "model": "gpt-6", "sourcePath": "/c/sessions", "costUsd": 3 }),
        ),
    ];
    let sources = vec![
        source("claude", "a", HOME, json!({})),
        source("codex", "a", "/c/sessions", json!({})),
    ];
    let readings = [reading("a", summary(EARLY, buckets, sources))];
    let all = shown(&readings);
    let providers: Vec<_> = all
        .providers
        .iter()
        .map(|row| (row.provider, row.sessions))
        .collect();
    assert_eq!(
        providers,
        [
            (UsageProviderKind::Codex, 3),
            (UsageProviderKind::Claude, 3)
        ]
    );
    assert_eq!(all.periods[6].cost, [3.0, 10.0]);

    let hidden = Shown {
        hidden: &[UsageProviderKind::Claude],
        ..Shown::default()
    };
    let codex = report(&readings, &august(), &hidden);
    assert_eq!((codex.totals.cost, codex.totals.sessions), (3.0, 3));
    let model = Shown {
        model: Some((UsageProviderKind::Claude, "claude-fable-5")),
        ..Shown::default()
    };
    assert_eq!(report(&readings, &august(), &model).totals.cost, 10.0);
    let nobody = Shown {
        servers: Some(&[]),
        ..Shown::default()
    };
    assert_eq!(
        report(&readings, &august(), &nobody).standing,
        Standing::Unpicked
    );
}

#[test]
fn a_server_says_how_far_it_is() {
    let claude = source("claude", "a", HOME, json!({}));
    let used = summary(EARLY, vec![bucket(json!({}))], vec![claude]);
    let mut first = Reading {
        summary: None,
        asking: true,
        ..reading("a", used.clone())
    };
    let report = shown(&[first.clone()]);
    assert_eq!((report.standing, report.partial), (Standing::Loading, true));
    assert_eq!(report.servers[0].status, "Scanning…");
    let report = shown(&[first.clone(), reading("b", used.clone())]);
    assert!(report.providers[0].growing);
    first.summary = Some(Arc::new(used));
    let report = shown(&[first.clone()]);
    assert_eq!(report.standing, Standing::Shown);
    assert_eq!(report.servers[0].status, "Refreshing…");
    assert!(!report.providers[0].growing);
    let away = Reading {
        summary: None,
        asking: false,
        phase: Phase::Offline,
        error: Some("No answer.".to_owned()),
        ..first
    };
    let report = shown(&[away]);
    assert_eq!(
        (report.standing, report.notes),
        (Standing::Failed, vec!["No answer.".to_owned()])
    );
}

#[test]
fn hours_say_which_day_and_which_of_two_they_are() {
    let new_york = TimeZone::get("America/New_York").unwrap();
    let window = Window::last(1, at("2026-11-01T17:30:40Z"), new_york);
    let hours = window.periods(Clock::Twelve);
    assert_eq!(hours.len(), 24);
    assert_eq!(
        (hours[0].label.as_str(), hours[0].long.as_str()),
        ("1 PM", "1 PM yesterday")
    );
    let twice: Vec<_> = hours[11..15]
        .iter()
        .map(|hour| hour.label.as_str())
        .collect();
    assert_eq!(twice, ["12 AM", "1 AM EDT", "1 AM EST", "2 AM"]);
    assert_eq!(window.periods(Clock::TwentyFour)[0].label, "13:00");
    assert_eq!(window.label(Clock::Twelve), "Oct 31, 1 PM to Nov 1, 12 PM");
    let input = window.input().unwrap();
    assert_eq!(
        input.since_time.as_deref(),
        Some("2026-10-31T17:30:00.000Z")
    );
    let counted = bucket(json!({ "day": "2026-11-01", "hourStart": "2026-11-01T06:30:00.000Z" }));
    assert_eq!(
        window.period_of(&serde_json::from_value(counted).unwrap()),
        Some(13)
    );

    let days = Window::last(30, at("2026-12-24T03:00:00Z"), TimeZone::UTC);
    assert_eq!(days.label(Clock::Twelve), "Nov 25 to Dec 24");
    assert_eq!(days.periods(Clock::Twelve).len(), 30);
    let counted = bucket(json!({ "day": "2026-12-24" }));
    assert_eq!(
        days.period_of(&serde_json::from_value(counted).unwrap()),
        Some(29)
    );
}

fn thread(id: &str, models: &[(&str, &str, f64, u64)]) -> Value {
    let models = models.iter().map(|(provider, model, cost, unpriced)| {
        json!({ "provider": provider, "model": model, "costUsd": cost,
            "records": 5, "unpricedRecords": unpriced,
            "totals": { "uncachedInputTokens": 100, "cachedInputTokens": 1000,
                "cacheCreationTokens": 10, "outputTokens": 50, "reasoningTokens": 20 } })
    });
    json!({ "threadId": id, "title": format!("Chat {id}"), "models": models.collect::<Vec<_>>() })
}

#[test]
fn chats_are_listed_by_cost_without_hidden_providers() {
    let more = json!({ "costUsd": 30, "sourcePath": HOME,
        "totals": { "uncachedInputTokens": 6000, "cachedInputTokens": 0,
            "cacheCreationTokens": 0, "outputTokens": 0, "reasoningTokens": 0 } });
    let folder = source("claude", "a", HOME, json!({}));
    let mut one = summary(EARLY, vec![bucket(more)], vec![folder]);
    one.threads = serde_json::from_value(json!([
        thread(
            "a",
            &[
                ("claude", "claude-fable-5", 2.0, 0),
                ("codex", "gpt-6-sol", 9.0, 0)
            ]
        ),
        thread(
            "b",
            &[
                ("claude", "claude-fable-5", 3.0, 1),
                ("claude", "unknown", 0.0, 5)
            ]
        ),
        thread("c", &[("codex", "gpt-6-sol", 7.0, 0)]),
    ]))
    .unwrap();
    let older = summary(EARLY, Vec::new(), Vec::new());
    let readings = [
        reading("desk", one.clone()),
        reading("laptop", older.clone()),
    ];
    let costs = |hidden: &[UsageProviderKind]| -> Vec<_> {
        let shown = Shown {
            hidden,
            ..Shown::default()
        };
        let found = report(&readings, &august(), &shown).by_chat.unwrap();
        assert_eq!(found.outside, (0.0, 0), "the laptop does not say");
        found
            .chats
            .into_iter()
            .map(|row| (row.thread, row.cost, row.tokens))
            .collect()
    };
    let row = |id: &str, cost, tokens| (id.to_owned(), Some(cost), tokens);
    assert_eq!(
        costs(&[]),
        [
            row("a", 11.0, 2320),
            row("c", 7.0, 1160),
            row("b", 3.0, 2320)
        ]
    );
    assert_eq!(
        costs(&[UsageProviderKind::Codex]),
        [row("b", 3.0, 2320), row("a", 2.0, 1160)]
    );
    assert_eq!(shown(&[reading("laptop", older)]).by_chat, None);
    let alone = shown(&[reading("desk", one.clone())]).by_chat.unwrap();
    assert_eq!(alone.outside, (9.0, 200));

    let used = chat_use(&one.threads.as_ref().unwrap()[1]).unwrap();
    assert_eq!((used.cost, used.partly_priced), (Some(3.0), true));
    let models: Vec<_> = used
        .models
        .iter()
        .map(|row| (row.model.as_str(), row.cost))
        .collect();
    assert_eq!(models, [("claude-fable-5", Some(3.0)), ("unknown", None)]);

    let mut unchanged = summary(LATE, Vec::new(), Vec::new());
    unchanged.not_modified = serde_json::from_value(json!(true)).unwrap();
    assert_eq!(filled(unchanged, Some(&one)).threads, one.threads);
}

fn config(change: impl FnOnce(&mut Value)) -> Arc<ServerConfig> {
    let mut config: Value = serde_json::from_str(CONFIG).unwrap();
    change(&mut config);
    Arc::new(serde_json::from_value(config).unwrap())
}

/// Makes a provider of the fixture into an account with limits.
fn with_account(config: &mut Value, driver: &str, name: &str, email: &str, limits: Value) {
    let providers = config["providers"].as_array_mut().unwrap();
    let provider = providers
        .iter_mut()
        .find(|provider| provider["driver"] == driver)
        .unwrap();
    provider["displayName"] = json!(name);
    provider["enabled"] = json!(true);
    provider["installed"] = json!(true);
    provider["availability"] = json!("available");
    provider["auth"] = json!({ "status": "authenticated", "email": email, "label": "Max" });
    provider["usageLimits"] = limits;
}

fn server(name: &str, config: Arc<ServerConfig>) -> Arc<ServerSnapshot> {
    Arc::new(ServerSnapshot {
        key: ServerKey::new(name),
        label: name.to_owned(),
        this_machine: false,
        url: String::new(),
        connection: ConnectionStatus {
            phase: Phase::Connected,
            ..ConnectionStatus::default()
        },
        config: Some(config),
        chats: ChatList::default(),
        clock_ahead: 0,
        notifications_error: None,
        ports: Vec::new(),
    })
}

#[test]
fn an_account_on_two_servers_is_one_row_with_the_newer_numbers() {
    let limits_at = |time: &str, used: f64| {
        json!({ "checkedAt": time, "windows": [
            { "id": "five_hour", "kind": "session", "label": "Session", "usedPercent": used, "resetsAt": LATE, "windowDurationMins": 300 },
        ] })
    };
    let desk = config(|config| {
        with_account(
            config,
            "claudeAgent",
            "Work",
            "Sam@example.test",
            limits_at(EARLY, 20.0),
        )
    });
    let laptop = config(|config| {
        with_account(
            config,
            "claudeAgent",
            "Claude Code",
            "sam@example.test",
            limits_at(LATE, 45.0),
        )
    });
    let servers = [server("desk", desk), server("laptop", laptop.clone())];
    let all = limits(&servers, None, &Asked::default());
    let accounts: Vec<_> = all
        .accounts
        .iter()
        .filter(|account| account.driver == "claudeAgent")
        .collect();
    assert_eq!(accounts.len(), 1);
    assert_eq!(
        (
            accounts[0].name.as_str(),
            accounts[0].windows[0].used_percent
        ),
        ("Work", 45.0)
    );
    assert_eq!(accounts[0].servers, ["desk", "laptop"]);
    assert_eq!(accounts[0].windows[0].minutes, Some(300));

    let failed =
        json!({ "checkedAt": LATE, "windows": [], "unavailable": { "reason": "probeFailed" } });
    let failed =
        config(|config| with_account(config, "claudeAgent", "Work", "sam@example.test", failed));
    let all = limits(
        &[server("desk", failed), server("laptop", laptop)],
        None,
        &Asked::default(),
    );
    let one = all
        .accounts
        .iter()
        .find(|account| account.driver == "claudeAgent")
        .unwrap();
    assert_eq!((one.problem.as_deref(), one.windows.len()), (None, 1));
    assert_eq!(
        limits(&[], None, &Asked::default()).standing,
        Standing::None
    );
}

#[test]
fn a_ring_shows_the_account_of_a_vendor_that_is_closest_to_an_end() {
    let window = |id: &str, kind: &str, used: f64| json!({ "id": id, "kind": kind, "label": id, "usedPercent": used });
    let work = |name: &str, email: &str, windows: Value| {
        let limits = json!({ "checkedAt": EARLY, "windows": windows });
        let config = config(|config| with_account(config, "claudeAgent", name, email, limits));
        server(name, config)
    };
    let calm = work(
        "Work",
        "sam@example.test",
        json!([
            window("seven_day_opus", "weekly", 99.0),
            window("five_hour", "session", 40.0),
            window("seven_day", "weekly", 81.4),
        ]),
    );
    let half = |left, tone| {
        Some(Half {
            left,
            tone,
            resets_at: None,
        })
    };
    let of_claude = |servers: &[Arc<ServerSnapshot>]| {
        let mut all = rings(servers).into_iter();
        all.find(|ring| ring.provider == UsageProviderKind::Claude)
    };
    let alone = of_claude(std::slice::from_ref(&calm)).unwrap();
    assert_eq!((alone.account, alone.short), (None, half(60, Tone::Plain)));
    assert_eq!(alone.week, half(19, Tone::Warning));

    let late = work(
        "Night",
        "ada@example.test",
        json!([window("five_hour", "session", 95.0)]),
    );
    let both = of_claude(&[calm, late]).unwrap();
    assert_eq!((both.account.as_deref(), both.week), (Some("Night"), None));
    assert_eq!(both.short, half(5, Tone::Error));

    let silent = work("Work", "sam@example.test", json!([]));
    assert_eq!(of_claude(&[silent]), None);
}

#[test]
fn an_account_is_named_by_the_folder_it_keeps() {
    let config = config(|config| {
        let limits = json!({ "checkedAt": EARLY, "windows": [] });
        with_account(config, "claudeAgent", "Work", "sam@example.test", limits);
        let id = config["providers"].as_array().unwrap().iter();
        let id = id
            .clone()
            .find(|provider| provider["driver"] == "claudeAgent")
            .unwrap()["instanceId"]
            .clone();
        config["settings"]["providerInstances"] = json!({
            id.as_str().unwrap(): { "driver": "claudeAgent", "config": { "homePath": "~/.claude-work" } },
        });
    });
    let folder = r"C:\Users\sam\.claude-work\projects";
    let summary = summary(
        EARLY,
        vec![bucket(json!({ "sourcePath": folder }))],
        vec![source("claude", "a", folder, json!({}))],
    );
    let known = Reading {
        config: Some(config),
        ..reading("a", summary)
    };
    assert_eq!(shown(&[known]).accounts[0].name, "Work");
}

fn price(model: &str, input: &str, output: &str) -> PriceRow {
    PriceRow {
        model: model.to_owned(),
        input: input.to_owned(),
        output: output.to_owned(),
        ..PriceRow::default()
    }
}

fn same(model: &str, other: &str) -> PriceRow {
    PriceRow {
        model: model.to_owned(),
        counts_as: other.to_owned(),
        ..PriceRow::default()
    }
}

#[test]
fn only_changed_prices_are_sent() {
    let before = [price("a", "1", "2"), price("b", "3", "4"), same("c", "a")];
    assert_eq!(price_patch(&before, &before), Ok(None));
    let after = [price("a", "1,5", "2"), same("b", "a"), PriceRow::default()];
    let patch = price_patch(&before, &after).unwrap().unwrap();
    let patch = serde_json::to_value(patch).unwrap();
    assert_eq!(
        patch,
        json!({
            "usagePriceOverrides": { "b": null, "a": { "inputCostPerMillionTokens": 1.5, "outputCostPerMillionTokens": 2 } },
            "usageModelAliases": { "c": null, "b": "a" },
        })
    );
}

#[test]
fn a_price_table_says_what_is_wrong_with_a_row() {
    let rows = [
        price("", "1", "2"),
        price("a", "1", ""),
        price("b", "-1", "2"),
        price("c", "inf", "2"),
        same("d", "d"),
        same("e", "f"),
        same("f", "e"),
        price("g", "0", "1e-3"),
        price("g", "0", "1"),
    ];
    let problems: Vec<_> = price_problems(&rows)
        .into_iter()
        .map(|one| (one.row, one.text, one.unfinished))
        .collect();
    let numbers = "Use non-negative numbers for prices.";
    let circle = "Models cannot count as each other in a circle.";
    let expected = [
        (0, "Enter a model ID.", true),
        (1, "Output is required.", true),
        (2, numbers, false),
        (3, numbers, false),
        (4, "Choose a different model.", false),
        (8, "This model is in the table twice.", false),
        (5, circle, false),
        (6, circle, false),
    ];
    assert_eq!(
        problems,
        expected.map(|(row, text, unfinished)| (row, text.to_owned(), unfinished))
    );
}

#[test]
fn a_big_quarter_is_added_up_at_once() {
    let mut buckets = Vec::new();
    for day in 1..=31 {
        for model in 0..200 {
            for path in 0..5 {
                buckets.push(bucket(json!({
                    "day": format!("2026-08-{day:02}"),
                    "model": format!("model-{model}"),
                    "sourcePath": format!("/home/{path}/.claude/projects"),
                })));
            }
        }
    }
    let count = buckets.len();
    let sources = (0..5)
        .map(|path| {
            source(
                "claude",
                "a",
                &format!("/home/{path}/.claude/projects"),
                json!({}),
            )
        })
        .collect();
    let readings = [reading("a", summary(EARLY, buckets, sources))];
    let begun = std::time::Instant::now();
    let report = shown(&readings);
    let took = begun.elapsed();
    eprintln!("{count} buckets in {took:?}");
    assert_eq!(report.totals.cost, count as f64 * 10.0);
    assert_eq!((report.models.len(), report.accounts.len()), (200, 5));
    assert!(took < std::time::Duration::from_secs(20), "{took:?}");
}
