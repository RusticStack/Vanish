//! `vanish usage`: what the running server knows about tokens, prices and limits, as JSON.

use serde_json::{Value, json};
use vanish_contracts::{
    ServerConfigStreamEvent, ServerProvider, SubscribeServerConfigInput, UsageLimitSourceSnapshot,
    UsageSummary, UsageSummaryInput, UsageTokenTotals, methods as m,
};
use vanish_settings::ownership::iso_now;

use super::args::{Args, BASE_DIR, Command, Opt, switch, value};
use super::link::Server;
use super::{Failure, Outcome, say_json};

const SINCE: Opt = value(
    "since",
    "DAY",
    "First day in UTC, as 2026-12-24 (default: today)",
);
const UNTIL: Opt = value("until", "DAY", "Last day in UTC, included (default: today)");
/// It is always JSON; a script that says so is not refused.
const JSON: Opt = switch("json", "Taken for uniformity: the output always is JSON");

pub(super) const COMMANDS: &[Command] = &[
    Command {
        name: "usage limits",
        about: "Print the last known limits of the subscriptions. Asks no vendor and uses up no reset",
        words: &[],
        options: &[JSON, BASE_DIR],
        run: |args| Box::pin(limits(args)),
    },
    Command {
        name: "usage tokens",
        about: "Print the tokens used in total and per model and day",
        words: &[],
        options: &[SINCE, UNTIL, JSON, BASE_DIR],
        run: |args| Box::pin(tokens(args)),
    },
    Command {
        name: "usage cost",
        about: "Print what the tokens would cost over the vendors' APIs, not what a subscription costs",
        words: &[],
        options: &[SINCE, UNTIL, JSON, BASE_DIR],
        run: |args| Box::pin(cost(args)),
    },
];

/// With what is left beside what is used.
fn window(window: &impl serde::Serialize) -> Value {
    let mut window = json!(window);
    let used = window["usedPercent"]
        .as_f64()
        .unwrap_or_default()
        .clamp(0.0, 100.0);
    window["remainingPercent"] = json!((100.0 - used).round() as u64);
    window
}

fn account(provider: &ServerProvider) -> Option<Value> {
    let limits = provider.usage_limits.as_ref()?;
    let credits = limits.reset_credits.as_ref().map(|credits| {
        json!({
            "availableCount": credits.available_count,
            "nextExpiresAt": credits.next_expires_at,
        })
    });
    let mut account = json!({
        "id": provider.instance_id,
        "driver": provider.driver,
        "displayName": provider.display_name,
        "email": provider.auth.email,
        "plan": provider.auth.label,
        "limits": {
            "checkedAt": limits.checked_at,
            "windows": limits.windows.iter().map(window).collect::<Vec<_>>(),
        },
    });
    if let Some(credits) = credits {
        account["limits"]["resetCredits"] = credits;
    }
    if let Some(unavailable) = &limits.unavailable {
        account["limits"]["unavailable"] = json!(unavailable);
    }
    Some(account)
}

fn source(source: &UsageLimitSourceSnapshot) -> Value {
    let accounts = source.quota_accounts.iter().flatten().map(|account| {
        let mut shown = json!(account);
        shown["windows"] = account.windows.iter().map(window).collect();
        shown
    });
    json!({
        "id": source.id,
        "label": source.label,
        "checkedAt": source.checked_at,
        "accounts": accounts.collect::<Vec<_>>(),
    })
}

async fn limits(args: &Args) -> Outcome {
    let wire = Server::find(args)?.rpc().await?;
    let input = SubscribeServerConfigInput {
        omit_keybindings: Some(true),
        usage_limit_sources: Some(true),
        ..SubscribeServerConfigInput::default()
    };
    // The addresses the user added follow the config, when there are any.
    let mut known: Option<Vec<Value>> = None;
    let report = wire.first::<m::SubscribeServerConfig, _>(&input, |event| {
        let sources = match event {
            ServerConfigStreamEvent::Snapshot(snapshot) => {
                let config = snapshot.config;
                known = Some(config.providers.iter().filter_map(account).collect());
                let asked = config
                    .settings
                    .usage_limit_sources
                    .values()
                    .any(|source| source.enabled);
                config.usage_limit_sources.or((!asked).then(Vec::new))
            }
            ServerConfigStreamEvent::UsageLimitSourcesUpdated(update) => {
                Some(update.payload.sources)
            }
            _ => None,
        }?;
        Some(json!({
            "readAt": iso_now(),
            "cached": true,
            "accounts": known.take()?,
            "quotaSources": sources.iter().map(source).collect::<Vec<_>>(),
        }))
    });
    say_json(&report.await?)
}

fn day(args: &Args, name: &str) -> Result<String, Failure> {
    let today: String = iso_now().chars().take(10).collect();
    let Some(day) = args.value(name) else {
        return Ok(today);
    };
    // The calendar is the contract's to know: 2026-02-30 is no day.
    let midnight = format!("{day}T00:00:00.000Z");
    let known = serde_json::from_value::<vanish_contracts::DateTimeUtc>(midnight.clone().into());
    match known {
        Ok(time) if time.to_string() == midnight => Ok(day.to_owned()),
        _ => Err(Failure::new(format!(
            "--{name} takes a day such as {today}, not {day}."
        ))),
    }
}

async fn summary(args: &Args) -> Result<UsageSummary, Failure> {
    let (since, until) = (day(args, "since")?, day(args, "until")?);
    if since > until {
        return Err(Failure::new("--since must not be after --until."));
    }
    let input = json!({ "sinceDay": since, "untilDay": until, "timeZone": "UTC" });
    let input: UsageSummaryInput =
        serde_json::from_value(input).map_err(|error| Failure::new(error.to_string()))?;
    let wire = Server::find(args)?.rpc().await?;
    wire.call::<m::ServerGetUsageSummary>(&input).await
}

async fn tokens(args: &Args) -> Outcome {
    let summary = summary(args).await?;
    let sum = |tokens: fn(&UsageTokenTotals) -> u64| -> u64 {
        summary
            .buckets
            .iter()
            .map(|bucket| tokens(&bucket.totals))
            .sum()
    };
    let uncached = sum(|totals| totals.uncached_input_tokens);
    let cached = sum(|totals| totals.cached_input_tokens);
    let created = sum(|totals| totals.cache_creation_tokens);
    let output = sum(|totals| totals.output_tokens);
    let mut report = json!(summary);
    report["totals"] = json!({
        "uncachedInputTokens": uncached,
        "cachedInputTokens": cached,
        "cacheCreationTokens": created,
        "outputTokens": output,
        "reasoningTokens": sum(|totals| totals.reasoning_tokens),
    });
    // Reasoning is part of the output.
    report["totalTokens"] = json!(uncached + cached + created + output);
    say_json(&report)
}

async fn cost(args: &Args) -> Outcome {
    let summary = summary(args).await?;
    let mut report = json!(summary);
    let buckets = summary.buckets.iter();
    report["costKind"] = "api-equivalent".into();
    report["costUsd"] = json!(
        buckets
            .clone()
            .fold(0.0, |sum, bucket| sum + bucket.cost_usd)
    );
    report["unpricedRecords"] = json!(buckets.map(|bucket| bucket.unpriced_records).sum::<u64>());
    say_json(&report)
}
