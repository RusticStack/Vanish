//! LiteLLM's public price table: fetched when a summary needs it, kept for a day in a file.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use vanish_contracts::{UsagePricing, UsagePricingStatus};

use crate::pricing::{self, RateTable};
use crate::{http, time};

/// Where the price table comes from, with the header each address needs.
pub const RATE_SOURCES: [(&str, &str); 2] = [
    (
        "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json",
        "application/json",
    ),
    (
        "https://api.github.com/repos/BerriAI/litellm/contents/model_prices_and_context_window.json?ref=main",
        "application/vnd.github.raw+json",
    ),
];

const TTL_MS: i64 = 24 * 60 * 60 * 1000;
const REFRESH_FLOOR_MS: i64 = 60 * 1000;
const DOCUMENT_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    fetched_at_ms: i64,
    document: Value,
}

struct State {
    table: Arc<RateTable>,
    /// Goes up with every table loaded, so summaries priced with an older one are not reused.
    version: u64,
    fetched_at_ms: Option<i64>,
    failed_at_ms: Option<i64>,
    status: UsagePricingStatus,
    loaded: bool,
    refreshing: bool,
    /// Unlisted models already looked for in a fresh table.
    looked_for: HashSet<String>,
}

pub(crate) struct Rates {
    state: Mutex<State>,
    /// Held while fetching, so one request goes out at a time.
    fetching: Mutex<()>,
    path: PathBuf,
    urls: Vec<(String, String)>,
}

/// The table and what a summary says about it, taken together.
pub(crate) struct Snapshot {
    pub table: Arc<RateTable>,
    pub version: u64,
    pub pricing: UsagePricing,
}

impl Rates {
    pub fn new(path: PathBuf, urls: Vec<(String, String)>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                table: Arc::new(RateTable::new()),
                version: 0,
                fetched_at_ms: None,
                failed_at_ms: None,
                status: UsagePricingStatus::Unavailable,
                loaded: false,
                refreshing: false,
                looked_for: HashSet::new(),
            }),
            fetching: Mutex::new(()),
            path,
            urls,
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.state();
        let source = self.urls.first().map_or(RATE_SOURCES[0].0, |url| &url.0);
        Snapshot {
            table: state.table.clone(),
            version: state.version,
            pricing: UsagePricing {
                status: state.status,
                source: source.to_owned(),
                fetched_at: state.fetched_at_ms.map(time::iso),
                known_models: state.table.len() as u64,
            },
        }
    }

    fn load(&self) {
        let mut state = self.state();
        if std::mem::replace(&mut state.loaded, true) {
            return;
        }
        let saved = std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok());
        let Some(saved) = saved else { return };
        let table = pricing::parse_table(&saved.document);
        if table.is_empty() {
            return;
        }
        state.table = Arc::new(table);
        state.version += 1;
        state.fetched_at_ms = Some(saved.fetched_at_ms);
        state.status = UsagePricingStatus::Cached;
    }

    fn is_current(state: &State, now: i64, max_age: i64) -> bool {
        let recent = |at: Option<i64>, age| at.is_some_and(|at| now - at < age);
        recent(state.fetched_at_ms, max_age) || recent(state.failed_at_ms, REFRESH_FLOOR_MS)
    }

    fn fetch(&self, max_age: i64) {
        let _fetching = self.fetching.lock().unwrap_or_else(PoisonError::into_inner);
        let now = time::now_ms();
        if Self::is_current(&self.state(), now, max_age) {
            return;
        }
        let fetched = self.urls.iter().find_map(|(url, accept)| {
            let body = http::get(url, &[("accept", accept)], 5, DOCUMENT_LIMIT)
                .inspect_err(|error| tracing::debug!(%error, url, "no price table"))
                .ok()?;
            let document: Value = serde_json::from_slice(&body).ok()?;
            let table = pricing::parse_table(&document);
            (!table.is_empty()).then_some((document, table))
        });
        let Some((document, table)) = fetched else {
            let mut state = self.state();
            state.failed_at_ms = Some(time::now_ms());
            if !state.table.is_empty() {
                state.status = UsagePricingStatus::Cached;
            }
            return;
        };
        {
            let mut state = self.state();
            state.table = Arc::new(table);
            state.version += 1;
            state.fetched_at_ms = Some(now);
            state.failed_at_ms = None;
            state.status = UsagePricingStatus::Fresh;
        }
        let saved = Saved {
            fetched_at_ms: now,
            document,
        };
        let written = serde_json::to_vec(&saved)
            .map_err(std::io::Error::from)
            .and_then(|bytes| crate::write_atomically(&self.path, &bytes));
        if let Err(error) = written {
            tracing::warn!(%error, "could not save the price table");
        }
    }

    /// Reads the saved table, so a summary kept from before is matched against it.
    pub fn ensure_saved(&self) {
        self.load();
    }

    /// Makes sure there is a table no older than a day, or than a minute when `force`d.
    /// A table that is only old is replaced in the background, so a summary does not wait.
    pub fn ensure(self: &Arc<Self>, force: bool) {
        self.load();
        let max_age = if force { REFRESH_FLOOR_MS } else { TTL_MS };
        {
            let mut state = self.state();
            if Self::is_current(&state, time::now_ms(), max_age) {
                return;
            }
            if !force && !state.table.is_empty() {
                state.status = UsagePricingStatus::Cached;
                if !std::mem::replace(&mut state.refreshing, true) {
                    let rates = Arc::clone(self);
                    std::thread::spawn(move || {
                        rates.fetch(TTL_MS);
                        rates.state().refreshing = false;
                    });
                }
                return;
            }
        }
        self.fetch(max_age);
    }

    /// Fetches early when a scan met a priceable model the table does not list, once per
    /// model against a fresh table.
    pub fn ensure_listed<'a>(self: &Arc<Self>, models: impl Iterator<Item = &'a str>) {
        let unlisted: Vec<String> = {
            let state = self.state();
            models
                .filter(|model| !state.looked_for.contains(*model))
                .filter(|model| pricing::is_unlisted(&state.table, model))
                .map(str::to_owned)
                .collect()
        };
        if unlisted.is_empty() {
            return;
        }
        self.ensure(true);
        let mut state = self.state();
        // After a failed fetch a later scan tries again.
        let fresh = state
            .fetched_at_ms
            .is_some_and(|at| time::now_ms() - at < REFRESH_FLOOR_MS);
        if fresh {
            state.looked_for.extend(unlisted);
        }
    }
}
