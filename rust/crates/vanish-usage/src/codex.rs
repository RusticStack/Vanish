//! Codex rollouts. A `token_count` line carries no model or service tier, so both are
//! carried forward from the lines before it, and its counters are checked against the last ones.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::reader::Line;
use crate::records::{self, Record, Speed, Strings, Totals};
use crate::time;

pub(crate) const MARKERS: &[&str] = &[
    "\"token_count\"",
    "\"token_usage_record\"",
    "\"turn_context\"",
    "\"thread_settings_applied\"",
    "\"session_meta\"",
];

// Forks copy and restamp parent history in a burst (0-40ms gaps); child usage follows a
// model turn (5s and more).
const FORK_COPY_MAX_GAP_MS: i64 = 1000;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

const INPUT: usize = 0;
const CACHED: usize = 1;
const CACHE_WRITE: usize = 2;
const OUTPUT: usize = 3;
const REASONING: usize = 4;
const TOTAL: usize = 5;

type Usage = [u64; 6];

fn valid(usage: Usage) -> Option<Usage> {
    (usage[CACHED].saturating_add(usage[CACHE_WRITE]) <= usage[INPUT]
        && usage[REASONING] <= usage[OUTPUT]
        && usage[TOTAL] >= usage[INPUT].saturating_add(usage[OUTPUT]))
    .then_some(usage)
}

fn count(value: &Value) -> Option<u64> {
    let count = value.as_f64()?;
    ((0.0..=MAX_SAFE_INTEGER).contains(&count) && count.fract() == 0.0).then_some(count as u64)
}

fn read_usage(value: Option<&Value>) -> Option<Usage> {
    let raw = value?.as_object()?;
    let input = count(raw.get("input_tokens")?)?;
    let output = count(raw.get("output_tokens")?)?;
    let optional = |name: &str, fallback: u64| raw.get(name).map_or(Some(fallback), count);
    valid([
        input,
        optional("cached_input_tokens", 0)?,
        optional("cache_write_input_tokens", 0)?,
        output,
        optional("reasoning_output_tokens", 0)?,
        optional("total_tokens", input + output)?,
    ])
}

fn add(previous: Option<Usage>, last: Usage) -> Option<Usage> {
    let previous = previous.unwrap_or_default();
    valid(std::array::from_fn(|i| previous[i].saturating_add(last[i])))
}

fn subtract(from: Usage, amount: Usage) -> Option<Usage> {
    let mut left = Usage::default();
    for i in 0..left.len() {
        left[i] = from[i].checked_sub(amount[i])?;
    }
    valid(left)
}

/// What a request is billed as is fixed when it is read, not when a later snapshot
/// reconciles it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Request {
    at_ms: i64,
    model: String,
    turn: String,
    speed: Speed,
    saw_settings: bool,
    usage: Usage,
}

/// What a resumed rollout needs from the lines already read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct State {
    model: String,
    speed: Speed,
    session: String,
    last_signature: Option<Usage>,
    cumulative: Option<Usage>,
    sequence_start: Option<(i64, Usage)>,
    cumulative_at_ms: Option<i64>,
    /// `token_usage_record`s since the last snapshot.
    unreported: Vec<Request>,
    ledger_active: bool,
    pub malformed: Vec<i64>,
    saw_session_meta: bool,
    model_provider: String,
    turn: String,
    saw_settings: bool,
    suppressing_fork_copies: bool,
    fork_copy_anchor_ms: i64,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    kind: Option<Value>,
    timestamp: Option<Value>,
    payload: Option<Payload>,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: Option<Value>,
    id: Option<Value>,
    session_id: Option<Value>,
    model_provider: Option<Value>,
    turn_id: Option<Value>,
    response_id: Option<Value>,
    model: Option<Value>,
    thread_settings: Option<Settings>,
    forked_from_id: Option<Value>,
    source: Option<Value>,
    info: Option<Value>,
    usage: Option<Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Settings {
    Applied { service_tier: Option<Value> },
    Other(serde::de::IgnoredAny),
}

fn text(value: &Option<Value>) -> Option<&str> {
    value.as_ref().and_then(Value::as_str)
}

fn is_fork(payload: &Payload) -> bool {
    text(&payload.forked_from_id).is_some()
        || payload
            .source
            .as_ref()
            .and_then(|source| source.get("subagent"))
            .and_then(|subagent| subagent.get("thread_spawn"))
            .and_then(|spawn| spawn.get("parent_thread_id"))
            .is_some_and(Value::is_string)
}

impl State {
    /// Forks start with a copy of the parent's lines; the first usage line past that burst
    /// ends the suppression for the rest of the rollout.
    fn is_fork_copy(&mut self, at_ms: i64) -> bool {
        if !self.suppressing_fork_copies {
            return false;
        }
        if at_ms - self.fork_copy_anchor_ms < FORK_COPY_MAX_GAP_MS {
            self.fork_copy_anchor_ms = at_ms;
            return true;
        }
        self.suppressing_fork_copies = false;
        self.last_signature = None;
        false
    }

    // Every move of the baseline dates it, so an older snapshot sent again is never a rewind.
    fn date_baseline(&mut self, at_ms: i64) {
        self.cumulative_at_ms = Some(self.cumulative_at_ms.map_or(at_ms, |at| at.max(at_ms)));
    }

    fn rebase(&mut self, cumulative: Usage, at_ms: i64) {
        self.cumulative = Some(cumulative);
        self.date_baseline(at_ms);
        self.unreported.clear();
        // Zeroed counters restart, so the sequence start measured before them is forgotten.
        if cumulative[INPUT] + cumulative[OUTPUT] == 0 {
            self.sequence_start = None;
        }
    }

    fn note_malformed(&mut self, at_ms: i64, count: usize) {
        self.malformed.extend(std::iter::repeat_n(at_ms, count));
    }

    fn request(&self, at_ms: i64, usage: Usage) -> Request {
        Request {
            at_ms,
            model: self.model.clone(),
            turn: self.turn.clone(),
            speed: self.speed,
            saw_settings: self.saw_settings,
            usage,
        }
    }

    fn record(&self, request: &Request, usage: Usage, strings: &mut Strings) -> Record {
        let unresolved = !request.saw_settings
            && self.model_provider == "openai"
            && !self.session.is_empty()
            && !request.turn.is_empty();
        let tokens = records::clamp_u32;
        Record {
            at_ms: request.at_ms,
            totals: Totals {
                // Codex counts the cached part inside `input_tokens`.
                uncached: tokens(usage[INPUT] - usage[CACHED] - usage[CACHE_WRITE]),
                cached: tokens(usage[CACHED]),
                cache_creation: tokens(usage[CACHE_WRITE]),
                output: tokens(usage[OUTPUT]),
                reasoning: tokens(usage[REASONING]),
            },
            cache_creation_1h: 0,
            cost: None,
            key: 0,
            model: records::intern(strings, &request.model),
            session: records::intern(strings, &self.session),
            turn: if unresolved {
                records::intern(strings, &request.turn)
            } else {
                0
            },
            speed: request.speed,
        }
    }

    /// Requests a snapshot never reported, when the ledger lines since the last snapshot
    /// explain the whole gap; `last` is the final one.
    fn bridge(&self, cumulative: Usage, last: Usage, pending: &[Request]) -> Option<Vec<Request>> {
        let previous = self.cumulative?;
        let final_request = pending.last()?;
        let explains = (0..previous.len()).all(|i| {
            let sum: i128 = pending.iter().map(|r| i128::from(r.usage[i])).sum();
            i128::from(cumulative[i]) - i128::from(previous[i]) == sum
        });
        if !explains {
            return None;
        }
        let remainder = subtract(final_request.usage, last)?;
        let mut bridged = pending[..pending.len() - 1].to_vec();
        bridged.push(Request {
            usage: remainder,
            ..final_request.clone()
        });
        bridged.retain(|request| request.usage[INPUT] + request.usage[OUTPUT] > 0);
        Some(bridged)
    }

    pub fn parse(&mut self, line: Line<'_>, strings: &mut Strings, out: &mut Vec<Record>) {
        let Some(entry) = line.decode::<Entry>() else {
            return;
        };
        let Some(payload) = entry.payload else {
            return;
        };
        let at_ms = text(&entry.timestamp).and_then(time::parse_ms);
        match text(&entry.kind) {
            Some("session_meta") => self.session_meta(at_ms, &payload),
            Some("turn_context") => {
                self.ledger_active = false;
                if let Some(model) = text(&payload.model) {
                    model.clone_into(&mut self.model);
                }
                // History recovery needs this context's own turn and model.
                self.turn = match (text(&payload.turn_id), text(&payload.model)) {
                    (Some(turn), Some(model)) if !model.is_empty() => turn.to_owned(),
                    _ => String::new(),
                };
            }
            Some("token_usage_record") => self.ledger(at_ms, &payload, strings, out),
            _ => match text(&payload.kind) {
                Some("thread_settings_applied") => {
                    self.saw_settings = true;
                    if let Some(Settings::Applied { service_tier }) = &payload.thread_settings {
                        self.speed = match text(service_tier) {
                            Some("priority" | "fast") => Speed::Fast,
                            Some("ultrafast") => Speed::Ultrafast,
                            _ => Speed::Standard,
                        };
                    }
                }
                Some("token_count") => self.token_count(at_ms, &payload, strings, out),
                _ => {}
            },
        }
    }

    fn session_meta(&mut self, at_ms: Option<i64>, payload: &Payload) {
        // Only the first one names this session; copied ancestors would misattribute.
        if self.saw_session_meta {
            return;
        }
        self.saw_session_meta = true;
        let id = payload.id.as_ref().or(payload.session_id.as_ref());
        if let Some(id) = id.and_then(Value::as_str) {
            id.clone_into(&mut self.session);
        }
        if let Some(provider) = text(&payload.model_provider) {
            provider.clone_into(&mut self.model_provider);
        }
        if let Some(at_ms) = at_ms.filter(|_| is_fork(payload)) {
            self.suppressing_fork_copies = true;
            self.fork_copy_anchor_ms = at_ms;
        }
    }

    /// The request ledger, which includes spending that context snapshots can leave out.
    fn ledger(
        &mut self,
        at_ms: Option<i64>,
        payload: &Payload,
        strings: &mut Strings,
        out: &mut Vec<Record>,
    ) {
        let (Some(at_ms), Some(usage)) = (at_ms, read_usage(payload.usage.as_ref())) else {
            return;
        };
        // Copied history is already billed in the parent.
        if self.model.is_empty() || self.is_fork_copy(at_ms) {
            return;
        }
        let Some(response) = text(&payload.response_id).filter(|id| !id.is_empty()) else {
            self.ledger_active = false;
            self.unreported.push(self.request(at_ms, usage));
            return;
        };
        self.ledger_active = true;
        let pending = std::mem::take(&mut self.unreported);
        for request in &pending {
            self.cumulative = add(self.cumulative, request.usage);
        }
        self.cumulative = add(self.cumulative, usage);
        self.date_baseline(at_ms);
        for request in &pending {
            out.push(self.record(request, request.usage, strings));
        }
        let mut record = self.record(&self.request(at_ms, usage), usage, strings);
        record.key = records::key(&["codex", &self.session, response]);
        out.push(record);
    }

    fn token_count(
        &mut self,
        at_ms: Option<i64>,
        payload: &Payload,
        strings: &mut Strings,
        out: &mut Vec<Record>,
    ) {
        let Some(info) = payload.info.as_ref().filter(|info| info.is_object()) else {
            return;
        };
        // Codex may send these counters again once the model or time is known.
        let Some(at_ms) = at_ms else { return };
        if self.model.is_empty() {
            return;
        }
        let last = read_usage(info.get("last_token_usage"));
        let raw = info.get("total_token_usage").filter(|raw| !raw.is_null());
        let cumulative = read_usage(raw);

        if self.is_fork_copy(at_ms) {
            // Already billed in the parent, but it sets the child's baseline.
            if let Some(cumulative) = cumulative {
                self.rebase(cumulative, at_ms);
            } else if let Some(last) = last
                && raw.is_none()
                && Some(last) != self.last_signature
            {
                self.cumulative = add(self.cumulative, last);
                self.date_baseline(at_ms);
            }
            self.last_signature = last;
            return;
        }

        // Snapshots can rewind on resume and omit compaction; identified requests rule.
        if self.ledger_active {
            if let Some(cumulative) = cumulative {
                self.rebase(cumulative, at_ms);
            }
            return;
        }

        let previous = self.cumulative;
        let previous_at_ms = self.cumulative_at_ms;
        // Only snapshots with `total_token_usage` rebase or consume `self.unreported`.
        let pending = if cumulative.is_some() {
            std::mem::take(&mut self.unreported)
        } else {
            Vec::new()
        };
        // A valid snapshot stays the next baseline even when its request is malformed.
        if let Some(cumulative) = cumulative {
            self.rebase(cumulative, at_ms);
        }
        let Some(last) = last.filter(|_| raw.is_none() || cumulative.is_some()) else {
            self.note_malformed(at_ms, 1);
            return;
        };
        // Counters with no input or output report context size, not a request.
        if last[INPUT] + last[OUTPUT] == 0 {
            self.last_signature = None;
            return;
        }
        if cumulative.is_some() && cumulative == previous {
            return;
        }
        if last[TOTAL] != last[INPUT] + last[OUTPUT] {
            self.note_malformed(at_ms, 1);
            return;
        }

        let mut unreported = Vec::new();
        if let Some(cumulative) = cumulative {
            // A session resumed in a new process restarts its counters at this request.
            let restarted = cumulative == last;
            let start = (at_ms, last);
            // Only the same event is a replay; a later request can restart with equal counters.
            if restarted && Some(start) == self.sequence_start {
                self.cumulative = previous;
                if previous_at_ms.is_none() {
                    self.cumulative_at_ms = None;
                }
                return;
            }
            let lowered = previous.is_some_and(|p| (0..p.len()).any(|i| cumulative[i] < p[i]));
            let rewound = lowered && previous_at_ms.is_some_and(|at| at_ms > at);
            let reconciled = match previous {
                Some(previous) if !rewound => (0..previous.len()).all(|i| {
                    i128::from(cumulative[i]) - i128::from(previous[i]) == i128::from(last[i])
                }),
                _ => subtract(cumulative, last).is_some(),
            };
            if !restarted && !reconciled {
                // `bridge` reads the baseline as it was before this snapshot moved it.
                let moved = std::mem::replace(&mut self.cumulative, previous);
                let bridged = self.bridge(cumulative, last, &pending);
                self.cumulative = moved;
                let Some(bridged) = bridged else {
                    // A rejected snapshot older than the baseline is a replay, not the next
                    // one. At the same time only lower counters are; zeroed ones still rebase.
                    let replayed = previous_at_ms.is_some_and(|at| {
                        at_ms < at
                            || (at_ms == at
                                && lowered
                                && cumulative[INPUT] + cumulative[OUTPUT] > 0)
                    });
                    if replayed {
                        self.cumulative = previous;
                        self.unreported = pending;
                    }
                    self.note_malformed(at_ms, 1);
                    return;
                };
                unreported = bridged;
            } else if !restarted && rewound {
                // Only the reported request can be billed out of those read before a rewind.
                let reported = pending.last().is_some_and(|r| r.usage == last);
                let discarded = pending.len() - usize::from(reported);
                self.note_malformed(at_ms, discarded);
            }
            if restarted {
                self.sequence_start = Some(start);
            }
        } else {
            if Some(last) == self.last_signature {
                return;
            }
            let Some(advanced) = add(previous, last) else {
                self.note_malformed(at_ms, 1);
                return;
            };
            self.cumulative = Some(advanced);
            self.date_baseline(at_ms);
        }
        self.last_signature = Some(last);
        for request in &unreported {
            out.push(self.record(request, request.usage, strings));
        }
        let request = self.request(at_ms, last);
        out.push(self.record(&request, last, strings));
    }
}
