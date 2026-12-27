//! Randomized proof that feeding a chat piece by piece gives the rows that
//! computing it from scratch gives, and that every update describes exactly what
//! changed.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use vanish_contracts::{
    OrchestrationV2ProjectedTurnItem as Item, OrchestrationV2ThreadProjection as Projection,
};
use vanish_timeline::*;

/// xorshift64*; a seed names a run that can be repeated.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.next() % limit.max(1) as u64).unwrap()
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

fn order(item: &Value) -> (u64, String) {
    (
        item["item"]["ordinal"].as_u64().unwrap(),
        item["item"]["id"].as_str().unwrap().to_owned(),
    )
}

fn decode(item: &Value) -> Item {
    serde_json::from_value(item.clone()).unwrap()
}

/// An item as recorded, and decoded once so that checking stays fast.
struct Recorded {
    value: Value,
    item: Item,
}

impl Recorded {
    fn new(value: Value) -> Self {
        let item = decode(&value);
        Self { value, item }
    }
}

/// What the timeline has been told, kept apart from it.
struct Model {
    settings: Settings,
    client: ClientState,
    view: View,
    items: Vec<Recorded>,
    context: ChatContext,
}

impl Model {
    /// The order a client keeps its items in.
    fn upsert(&mut self, item: Value) {
        let id = &item["sourceItemId"];
        if let Some(at) = self
            .items
            .iter()
            .position(|other| &other.value["sourceItemId"] == id)
        {
            let old = &self.items[at].value;
            if old["sourceThreadId"] == item["sourceThreadId"]
                && old["visibility"] == item["visibility"]
                && old["item"]["ordinal"] == item["item"]["ordinal"]
            {
                self.items[at] = Recorded::new(item);
                return;
            }
            self.items.remove(at);
        }
        let own = order(&item);
        let at = self
            .items
            .iter()
            .position(|other| other.value["visibility"] == "local" && order(&other.value) > own)
            .unwrap_or(self.items.len());
        self.items.insert(at, Recorded::new(item));
    }

    fn fresh(&self) -> Timeline {
        let mut timeline = Timeline::new(self.settings.clone()).unwrap();
        timeline.set_view(self.view.clone());
        timeline.set_client(self.client.clone());
        timeline.load(
            self.items.iter().map(|r| r.item.clone()).collect(),
            self.context.clone(),
        );
        timeline
    }
}

/// Applies the update to the rows as they were and requires the rows as they are.
fn check(model: &Model, timeline: &Timeline, before: &[Arc<Row>], update: &Update, what: &str) {
    let rows = timeline.rows();
    let mut mirror = before.to_vec();
    for &index in update.removed.iter().rev() {
        mirror.remove(index);
    }
    for &index in &update.inserted {
        mirror.insert(index, Arc::clone(&rows[index]));
    }
    for &index in &update.changed {
        mirror[index] = Arc::clone(&rows[index]);
    }
    assert_eq!(mirror.len(), rows.len(), "{what}: {update:?}");
    for (index, (mirrored, row)) in mirror.iter().zip(rows).enumerate() {
        assert!(
            Arc::ptr_eq(mirrored, row),
            "{what}: row {index} {} changed without being listed: {update:?}",
            row.key
        );
    }
    let mut keys = HashSet::new();
    for row in rows {
        assert!(keys.insert(&row.key), "{what}: duplicate key {}", row.key);
    }
    let fresh = model.fresh();
    let kinds = |rows: &[Arc<Row>]| rows.iter().map(|r| r.key.to_string()).collect::<Vec<_>>();
    assert_eq!(kinds(rows), kinds(fresh.rows()), "{what}");
    for (row, expected) in rows.iter().zip(fresh.rows()) {
        assert_eq!(row, expected, "{what}");
    }
    assert_eq!(timeline.working(), fresh.working(), "{what}");
    assert_eq!(timeline.item_count(), model.items.len(), "{what}");
    for recorded in &model.items {
        let held = timeline.item(recorded.item.source_item_id.as_str());
        assert_eq!(held.map(|source| &**source), Some(&recorded.item), "{what}");
    }
    // Every message that offers to go back has a checkpoint of the chat to go back to.
    for row in rows {
        if let RowKind::Message(message) = &row.kind
            && let Some(turn) = message.revert_turn_count
        {
            let target = timeline.rewind_target(u64::from(turn)).unwrap();
            let checkpoints = &model.context.checkpoints;
            let found = checkpoints
                .iter()
                .find(|checkpoint| checkpoint.id.as_str() == target.checkpoint);
            assert_eq!(
                found.map(|checkpoint| checkpoint.scope_id.as_str()),
                Some(&*target.scope),
                "{what}"
            );
        }
    }
}

/// The context while the items up to here have arrived: the newest run works.
fn context_at(projection: &Value, run_id: &Value, live: bool) -> ChatContext {
    let mut projection = projection.clone();
    let runs = projection["runs"].as_array().unwrap().clone();
    if let Some(run) = runs.iter().find(|run| &run["id"] == run_id) {
        let ordinal = run["ordinal"].as_u64().unwrap();
        projection["runs"] = runs
            .iter()
            .filter(|r| r["ordinal"].as_u64().unwrap() <= ordinal)
            .cloned()
            .map(|mut r| {
                if live && &r["id"] == run_id {
                    r["status"] = "running".into();
                    r["completedAt"] = Value::Null;
                }
                r
            })
            .collect::<Vec<_>>()
            .into();
    }
    let projection: Projection = serde_json::from_value(projection).unwrap();
    ChatContext::from_projection(&projection)
}

fn random_view(random: &mut Random, rows: &[Arc<Row>], view: &mut View) {
    let toggle = |set: &mut HashSet<String>, id: &str| {
        if !set.remove(id) {
            set.insert(id.to_owned());
        }
    };
    let mut candidates: Vec<(u8, String)> = Vec::new();
    for row in rows {
        match &row.kind {
            RowKind::TurnFold(f) => candidates.push((0, f.fold_id.to_string())),
            RowKind::AttemptFold(f) => candidates.push((1, f.attempt_id.to_string())),
            RowKind::WorkToggle(t) => candidates.push((2, t.group_id.to_string())),
            RowKind::WorkLive(w) => candidates.push((2, w.group_id.to_string())),
            RowKind::Working(w) => {
                candidates.extend(w.agents.iter().map(|a| (2, a.group_id.to_string())));
            }
            RowKind::Event(e) => {
                candidates.extend(
                    e.agent_disclosure
                        .iter()
                        .map(|a| (2, a.group_id.to_string())),
                );
            }
            _ => {}
        }
    }
    if candidates.is_empty() {
        return;
    }
    let (kind, id) = &candidates[random.below(candidates.len())];
    let set = match kind {
        0 => &mut view.expanded_run_ids,
        1 => &mut view.expanded_attempt_ids,
        _ => &mut view.expanded_group_ids,
    };
    toggle(set, id);
}

/// Streams one recorded chat into a timeline, with interruptions.
fn replay(projection: &Value, seed: u64, name: &str) -> usize {
    let mut random = Random(seed | 1);
    let recorded = projection["visibleTurnItems"].as_array().unwrap();
    let mut model = Model {
        settings: Settings {
            workspace_root: Some("/repo".into()),
            tool_call_visibility: match random.below(8) {
                0 => ToolCallVisibility::Zen,
                1 => ToolCallVisibility::HideSuccessful,
                2 => ToolCallVisibility::HideAll,
                _ => ToolCallVisibility::ShowAll,
            },
            ..Settings::default()
        },
        client: ClientState::default(),
        view: View::default(),
        items: Vec::new(),
        context: ChatContext::default(),
    };
    let mut timeline = Timeline::new(model.settings.clone()).unwrap();
    let mut contexts: HashMap<(String, bool), ChatContext> = HashMap::new();
    let mut context_of = |run_id: &Value, live: bool| {
        contexts
            .entry((run_id.to_string(), live))
            .or_insert_with(|| context_at(projection, run_id, live))
            .clone()
    };
    let mut steps = 0;
    let mut step = |model: &Model,
                    timeline: &mut Timeline,
                    what: &str,
                    act: &mut dyn FnMut(&mut Timeline) -> Update| {
        let before = timeline.rows().to_vec();
        let update = act(timeline);
        steps += 1;
        check(
            model,
            timeline,
            &before,
            &update,
            &format!("{name} seed {seed} step {steps} ({what})"),
        );
    };
    for (position, item) in recorded.iter().enumerate() {
        let run_id = item["item"]["runId"].clone();
        if !run_id.is_null() {
            model.context = context_of(&run_id, true);
            let context = model.context.clone();
            step(&model, &mut timeline, "context", &mut |t| {
                t.change_context(|held| *held = context.clone())
            });
        }
        let kind = item["item"]["type"].as_str().unwrap().to_owned();
        let id = item["sourceItemId"].as_str().unwrap().to_owned();
        let text_key = match kind.as_str() {
            "assistant_message" | "reasoning" => Some("text"),
            "proposed_plan" => Some("markdown"),
            _ => None,
        };
        let text = text_key
            .and_then(|key| item["item"][key].as_str())
            .unwrap_or_default()
            .to_owned();
        if let Some(key) = text_key.filter(|_| !text.is_empty()) {
            // Arrives streaming, piece by piece.
            let mut live = item.clone();
            live["item"][key] = "".into();
            live["item"]["status"] = "running".into();
            live["item"]["completedAt"] = Value::Null;
            if kind != "proposed_plan" {
                live["item"]["streaming"] = true.into();
            }
            model.upsert(live.clone());
            step(&model, &mut timeline, "start", &mut |t| {
                t.upsert_item(decode(&live))
            });
            let chars: Vec<char> = text.chars().collect();
            let mut sent = 0;
            while sent < chars.len() {
                let take = 1 + random.below(chars.len().div_ceil(3));
                let chunk: String = chars[sent..chars.len().min(sent + take)].iter().collect();
                sent += take;
                let at = model
                    .items
                    .iter()
                    .position(|other| other.value["sourceItemId"] == id.as_str())
                    .unwrap();
                let grown = format!(
                    "{}{chunk}",
                    model.items[at].value["item"][key].as_str().unwrap()
                );
                let mut value = model.items[at].value.take();
                value["item"][key] = grown.into();
                model.items[at] = Recorded::new(value);
                step(&model, &mut timeline, "append", &mut |t| {
                    t.append_text(&id, &chunk)
                });
                // The server may send an item again without a change.
                if random.chance(25) {
                    let at = model
                        .items
                        .iter()
                        .position(|other| other.value["sourceItemId"] == id.as_str())
                        .unwrap();
                    let again = model.items[at].item.clone();
                    step(&model, &mut timeline, "again", &mut |t| {
                        t.upsert_item(again.clone())
                    });
                }
            }
        }
        model.upsert(item.clone());
        step(&model, &mut timeline, &kind, &mut |t| {
            t.upsert_item(decode(item))
        });
        // Text for an older item, and an item whose place changes.
        if random.chance(10) && !model.items.is_empty() {
            let at = random.below(model.items.len());
            let mut value = model.items[at].value.clone();
            let id = value["sourceItemId"].as_str().unwrap().to_owned();
            let key = match value["item"]["type"].as_str() {
                Some("assistant_message" | "reasoning") => Some("text"),
                Some("proposed_plan") => Some("markdown"),
                _ => None,
            };
            if let Some(key) = key {
                let grown = format!("{} more", value["item"][key].as_str().unwrap());
                value["item"][key] = grown.into();
                model.items[at] = Recorded::new(value);
                step(&model, &mut timeline, "late append", &mut |t| {
                    t.append_text(&id, " more")
                });
            } else {
                let ordinal = value["item"]["ordinal"].as_u64().unwrap();
                value["item"]["ordinal"] =
                    (ordinal + 1 + u64::try_from(random.below(30)).unwrap()).into();
                model.upsert(value.clone());
                step(&model, &mut timeline, "moved", &mut |t| {
                    t.upsert_item(decode(&value))
                });
            }
        }
        if random.chance(3) {
            model.settings.tool_call_visibility = match random.below(4) {
                0 => ToolCallVisibility::Zen,
                1 => ToolCallVisibility::HideSuccessful,
                2 => ToolCallVisibility::HideAll,
                _ => ToolCallVisibility::ShowAll,
            };
            let settings = model.settings.clone();
            step(&model, &mut timeline, "settings", &mut |t| {
                t.set_settings(settings.clone()).unwrap()
            });
        }
        // A reconnect: the whole chat arrives again.
        if random.chance(3) {
            let items: Vec<Item> = model.items.iter().map(|r| r.item.clone()).collect();
            let context = model.context.clone();
            step(&model, &mut timeline, "reload", &mut |t| {
                t.load(items.clone(), context.clone())
            });
        }
        // Output grows while a call runs, without a change of state.
        if random.chance(15) && !model.items.is_empty() {
            let at = random.below(model.items.len());
            let mut value = model.items[at].value.clone();
            let key = match value["item"]["type"].as_str() {
                Some("command_execution") => Some("output"),
                Some("dynamic_tool" | "file_change" | "file_search" | "web_search") => {
                    Some("title")
                }
                _ => None,
            };
            if let Some(key) = key {
                let grown = format!("{} more", value["item"][key].as_str().unwrap_or_default());
                value["item"][key] = grown.into();
                model.upsert(value.clone());
                step(&model, &mut timeline, "output", &mut |t| {
                    t.upsert_item(decode(&value))
                });
            }
        }
        if random.chance(20) {
            random_view(&mut random, timeline.rows(), &mut model.view);
            let view = model.view.clone();
            step(&model, &mut timeline, "view", &mut |t| {
                t.set_view(view.clone())
            });
        }
        // What a server sends at once goes in with one pass: text before and after a change that
        // needs the pass.
        if random.chance(15) && model.items.len() > 1 {
            let texts: Vec<String> = model
                .items
                .iter_mut()
                .rev()
                .filter(|r| r.value["item"]["type"] == "assistant_message")
                .take(2)
                .map(|recorded| {
                    let mut value = recorded.value.take();
                    let grown = format!("{} more", value["item"]["text"].as_str().unwrap());
                    value["item"]["text"] = grown.into();
                    *recorded = Recorded::new(value);
                    recorded.item.source_item_id.as_str().to_owned()
                })
                .collect();
            model.client.sending = !model.client.sending;
            let client = model.client.clone();
            step(&model, &mut timeline, "batch", &mut |t| {
                let batch = t.begin();
                if let Some(first) = texts.first() {
                    assert!(t.append_text(first, " more").is_empty());
                }
                assert!(t.set_client(client.clone()).is_empty());
                if let Some(second) = texts.get(1) {
                    t.append_text(second, " more");
                }
                t.finish(batch)
            });
        }
        if random.chance(6) {
            model.client.sending = !model.client.sending;
            let client = model.client.clone();
            step(&model, &mut timeline, "client", &mut |t| {
                t.set_client(client.clone())
            });
        }
        // A steer the client has sent and the server has not recorded.
        // A copy of `/compact` would claim its run's compaction row twice, which
        // no real client message does: it has no run before the server records it.
        if random.chance(5)
            && item["item"]["type"] == "user_message"
            && item["item"]["text"] != "/compact"
        {
            let mut steer = item.clone();
            let steer_id = format!("optimistic-{position}");
            steer["sourceItemId"] = steer_id.clone().into();
            steer["item"]["id"] = steer_id.clone().into();
            steer["item"]["messageId"] = steer_id.into();
            steer["item"]["inputIntent"] = if random.chance(50) {
                "steer".into()
            } else {
                "turn_start".into()
            };
            model.client.optimistic_messages = vec![Arc::new(decode(&steer))];
            let client = model.client.clone();
            step(&model, &mut timeline, "optimistic", &mut |t| {
                t.set_client(client.clone())
            });
        }
        // The turn settles when the next item belongs to another run.
        let next_run = recorded
            .get(position + 1)
            .map(|next| &next["item"]["runId"]);
        if !run_id.is_null() && next_run != Some(&run_id) {
            model.context = context_of(&run_id, false);
            let context = model.context.clone();
            step(&model, &mut timeline, "settled", &mut |t| {
                t.change_context(|held| *held = context.clone())
            });
        }
    }
    steps
}

/// The full recordings, longest first.
fn recordings() -> Vec<(String, Value)> {
    let (cases, _) = common::cases();
    let mut found: Vec<(String, Value)> = cases
        .into_iter()
        .filter(|case| case.name.ends_with(" full"))
        .map(|case| (case.name, case.projection))
        .collect();
    found.sort_by_key(|(_, p)| std::cmp::Reverse(p["visibleTurnItems"].as_array().unwrap().len()));
    found
}

/// How many seeds each chat is replayed with; raise it for a longer search.
fn rounds() -> u64 {
    std::env::var("TIMELINE_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(1)
}

#[test]
fn streamed_chats_match_from_scratch() {
    let recordings = recordings();
    let mut steps = 0;
    for (index, (name, projection)) in recordings.iter().enumerate() {
        for round in 1..=rounds() {
            steps += replay(
                projection,
                round * 1_000_003 + u64::try_from(index).unwrap(),
                name,
            );
        }
    }
    println!("{} chats, {steps} updates checked", recordings.len());
}

/// Several recorded chats one after another, so that earlier turns are cached.
#[test]
fn long_chats_match_from_scratch() {
    let recordings = recordings();
    let mut steps = 0;
    for seed in 1..=3 * rounds() {
        let mut random = Random(seed * 77 + 1);
        let chosen: Vec<Value> = (0..5)
            .map(|_| recordings[random.below(recordings.len())].1.clone())
            .collect();
        steps += replay(&common::join(&chosen), seed, "joined");
    }
    println!("{steps} updates checked");
}

/// A thought grows in place inside the rows of its turn. When an earlier turn changes, those rows
/// are used again, and have to hold the text that came since.
#[test]
fn a_streaming_thought_keeps_its_text_when_an_earlier_turn_changes() {
    let chats: Vec<Value> = recordings().into_iter().map(|(_, chat)| chat).collect();
    let mut seen = 0;
    for pair in chats.windows(2) {
        let mut chat = common::join(pair);
        let Some(run) = chat["runs"].as_array_mut().unwrap().last_mut() else {
            continue;
        };
        run["status"] = "running".into();
        run["completedAt"] = Value::Null;
        let run = run["id"].clone();
        let rows = chat["visibleTurnItems"].as_array().unwrap();
        let earlier = rows
            .iter()
            .find(|row| row["item"]["type"] == "command_execution" && row["item"]["runId"] != run);
        let Some(mut earlier) = earlier.cloned() else {
            continue;
        };
        let mut thought = rows.last().unwrap().clone();
        thought["sourceItemId"] = "thought".into();
        let ordinal = thought["item"]["ordinal"].as_u64().unwrap() + 1;
        thought["item"] = serde_json::json!({
            "id": "thought", "threadId": thought["item"]["threadId"], "runId": run,
            "nodeId": null, "providerThreadId": null, "providerTurnId": null,
            "nativeItemRef": null, "parentItemId": null, "ordinal": ordinal, "status": "running",
            "title": null, "startedAt": earlier["item"]["startedAt"], "completedAt": null,
            "updatedAt": earlier["item"]["updatedAt"], "type": "reasoning", "text": "First",
            "streaming": true,
        });
        let projection: Projection = serde_json::from_value(chat.clone()).unwrap();
        let mut model = Model {
            settings: Settings::default(),
            client: ClientState::default(),
            view: View::default(),
            items: rows.iter().cloned().map(Recorded::new).collect(),
            context: ChatContext::from_projection(&projection),
        };
        model.upsert(thought.clone());
        let mut timeline = model.fresh();

        timeline.append_text("thought", " and second");
        thought["item"]["text"] = "First and second".into();
        model.upsert(thought);
        let shows = |timeline: &Timeline| {
            timeline.rows().iter().any(|row| {
                matches!(&row.kind, RowKind::WorkLive(live) if live.thought.as_ref().is_some_and(|line| line.contains("second")))
            })
        };
        seen += usize::from(shows(&timeline));

        earlier["item"]["ordinal"] = (earlier["item"]["ordinal"].as_u64().unwrap() + 1).into();
        model.upsert(earlier.clone());
        let before = timeline.rows().to_vec();
        let update = timeline.upsert_item(decode(&earlier));
        check(
            &model,
            &timeline,
            &before,
            &update,
            "an earlier turn changes",
        );
    }
    assert!(seen > 0, "no thought was live");
}

/// The server's find names a message by its message id, everything else by its item's.
#[test]
fn a_message_is_found_by_its_own_id_also_inside_a_fold() {
    let mut folded = 0;
    for (name, projection) in recordings() {
        let projection: Projection = serde_json::from_value(projection).unwrap();
        let mut timeline = Timeline::new(Settings::default()).unwrap();
        timeline.load_projection(&projection);
        for item in &projection.visible_turn_items {
            let message = match &item.item {
                vanish_contracts::OrchestrationV2TurnItem::UserMessage(v) => v.message_id.as_str(),
                vanish_contracts::OrchestrationV2TurnItem::AssistantMessage(v) => {
                    v.message_id.as_str()
                }
                _ => continue,
            };
            let id = item.source_item_id.as_str();
            if message == id {
                continue;
            }
            let found = timeline.entry(message).unwrap();
            assert_eq!(found.source_item_id.as_str(), id, "{name}");
            let fold = timeline.fold_containing(message);
            assert_eq!(fold, timeline.fold_containing(id), "{name}: {message}");
            folded += usize::from(fold.is_some());
        }
    }
    assert!(folded > 0, "no recording folds a message");
}
