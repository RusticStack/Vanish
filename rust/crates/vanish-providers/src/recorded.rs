//! Compares pure functions with their recorded answers (`tests/fixtures/pure.jsonl`).

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use vanish_contracts::{
    DateTimeUtc, ProviderOptionSelection, ServerProvider, ServerProviderModel,
    ServerProviderWorkspaceSnapshot,
};

use crate::models::claude::{ClaudeCatalog, Reported, reported_models};
use crate::models::{self, codex_family, codex_update_required, with_custom_models};
use crate::{compat, snapshot, version};

fn read<T: DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{error}: {value}"))
}

fn now(input: &Value) -> DateTimeUtc {
    DateTimeUtc::parse(input["now"].as_str().unwrap_or("2026-11-12T10:00:00.000Z")).unwrap()
}

fn claude(input: &Value) -> ClaudeCatalog {
    let custom = input.get("custom").cloned().unwrap_or_else(|| json!([]));
    ClaudeCatalog::new(&read::<Vec<_>>(&custom), now(input))
}

fn answer(name: &str, input: &Value) -> Value {
    let text = |key: &str| input[key].as_str();
    match name {
        "compare" => {
            let order = version::compare(input[0].as_str().unwrap(), input[1].as_str().unwrap());
            json!(order as i8)
        }
        "rate" => json!(compat::rate(text("driver").unwrap(), text("version"))),
        "claude.models" => {
            let custom: Vec<_> = read(&input["custom"]);
            json!(with_custom_models(
                claude(input).for_version(text("version")),
                &custom,
                Some(&read(&json!({ "optionDescriptors": [] }))),
            ))
        }
        "claude.reported" => {
            let Reported {
                models,
                has_other_models,
            } = claude(input).reported(
                &read::<Vec<_>>(&input["custom"]),
                &reported_models(&input["reported"]),
            );
            json!({ "models": models, "hasNonCatalogModels": has_other_models })
        }
        "claude.routes" => {
            let catalog = claude(input);
            let routed = catalog.with_routes(&reported_models(&input["reported"]));
            catalog
                .all()
                .into_iter()
                .map(|model| {
                    let compiled = routed.compile(&model.slug, &[]);
                    (model.slug, json!(compiled.api_model))
                })
                .collect()
        }
        "claude.updateRequired" => json!(claude(input).update_required(text("version"))),
        "claude.upgradeMessage" => {
            json!(claude(input).upgrade_message(text("version"), text("latest")))
        }
        "claude.reportedSlug" => json!(claude(&json!({})).reported_slug(input.as_str().unwrap())),
        "claude.compile" => {
            let options: Vec<ProviderOptionSelection> = read(&input["options"]);
            let selection = claude(input).compile(text("model").unwrap(), &options);
            let mut settings = json!({});
            for (key, value) in [
                ("alwaysThinkingEnabled", selection.thinking),
                ("fastMode", selection.fast_mode),
                ("ultracode", selection.ultracode),
            ] {
                if let Some(value) = value {
                    settings[key] = json!(value);
                }
            }
            json!({
                "apiModelId": selection.api_model,
                "effort": selection.effort,
                "promptEffort": selection.ultrathink.then_some("ultrathink"),
                "settings": settings,
                "pinnedAlias": selection.pinned_alias,
                "contextWindow": selection.context_window,
            })
        }
        "codex.models" => {
            let mut list: Vec<ServerProviderModel> = read(&input["models"]);
            let version = text("version").map(|version| version.trim_start_matches('v'));
            let update_required = codex_update_required(&list, version, now(input));
            models::catalog("codex")
                .unwrap()
                .apply(&mut list, codex_family);
            json!({ "models": list, "updateRequired": update_required })
        }
        "withCustom" => json!(with_custom_models(
            read(&input["models"]),
            &read::<Vec<_>>(&input["custom"]),
            None
        )),
        "merge" => {
            let previous: Option<ServerProvider> = read(&input["previous"]);
            json!(snapshot::merge(previous.as_ref(), read(&input["next"])))
        }
        "hydrate" => json!(snapshot::hydrate(
            read(&input["fallbackProvider"]),
            read(&input["cachedProvider"])
        )),
        "order" => {
            let mut providers: Vec<ServerProvider> = read(input);
            providers.sort_by(snapshot::order);
            providers
                .iter()
                .map(|provider| json!(provider.instance_id))
                .collect()
        }
        "workspace" => {
            let mut provider: ServerProvider = read(&input["provider"]);
            let mut scan = input["scan"].clone();
            scan["cwd"] = input["cwd"].clone();
            let fields = scan.as_object_mut().unwrap();
            if let Some(folder) = text("fallbackCwd") {
                fields.insert("fallbackCwd".to_owned(), json!(folder));
            }
            for (from, to) in [
                ("workspaceModels", "models"),
                ("workspaceModelsPending", "modelsPending"),
            ] {
                if let Some(value) = fields.remove(from) {
                    fields.insert(to.to_owned(), value);
                }
            }
            snapshot::put_workspace(
                &mut provider,
                read::<ServerProviderWorkspaceSnapshot>(&scan),
            );
            json!(provider)
        }
        other => panic!("no answer for {other}"),
    }
}

/// The recordings leave out what JavaScript has as `undefined`.
fn without_nulls(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.retain(|_, value| !value.is_null());
            fields.values_mut().for_each(without_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(without_nulls),
        _ => {}
    }
}

#[test]
fn answers_are_the_recorded_ones() {
    let recorded = include_str!("../tests/fixtures/pure.jsonl");
    let mut wrong = Vec::new();
    let mut count = 0;
    for line in recorded.lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["fn"].as_str().unwrap();
        let mut expected = case["output"].clone();
        let mut actual = answer(name, &case["input"]);
        without_nulls(&mut expected);
        without_nulls(&mut actual);
        count += 1;
        if actual != expected {
            wrong.push(format!(
                "{name} {}\n  expected {expected}\n  actual   {actual}",
                case["input"]
            ));
        }
    }
    assert!(count > 1000, "{count} cases");
    assert!(
        wrong.is_empty(),
        "{} of {count} differ:\n{}",
        wrong.len(),
        wrong.iter().take(6).cloned().collect::<Vec<_>>().join("\n")
    );
}
