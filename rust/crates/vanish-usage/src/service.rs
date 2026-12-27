//! The usage screen's read: find the transcripts of the allowed accounts, read what is new,
//! and add it up. Nothing runs unless something asks.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine;
use sha2::{Digest, Sha256};
use vanish_contracts::{
    ModelSelection, ProviderDriverKind, ProviderInstanceId, ProviderOptionSelectionValue,
    ProviderUsageAccess, ServerSettings,
    ServerSettingsFullWireUsageHistoryRetentionDays as Retention, ThreadId, UsageAccessRequest,
    UsageBucket, UsageModelFilter, UsagePricing, UsageProviderKind, UsageReadError,
    UsageReadErrorReason, UsageResolution, UsageSource, UsageSourceFingerprint, UsageSourceStatus,
    UsageSummary, UsageSummaryInput, UsageThread, lit,
};

use crate::aggregate::{
    Aggregator, Chats, Prices, View, Window, canonical_filter, resolve_aliases,
};
use crate::cache::{self, CachedSource, FileEntry, ScanCache};
use crate::rates::{RATE_SOURCES, Rates};
use crate::reader::{self, Format, Parsed};
use crate::records::{self, Record, Speed, name};
use crate::sources::{self, ANTIGRAVITY, CLAUDE, CODEX, Places};
use crate::{antigravity, pricing, sample, time};

/// Version of the summary's shape.
const CONTRACT_VERSION: u32 = 6;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const MTIME_SLACK_MS: i64 = 36 * 60 * 60 * 1000;
const SUMMARIES_KEPT: usize = 16;
const READERS: usize = 4;

/// What usage needs from the rest of the server. Calls come from blocking threads.
pub trait Host: Send + Sync + 'static {
    /// The server's settings as they are now.
    ///
    /// # Errors
    ///
    /// With the reason, when they cannot be read.
    fn settings(&self) -> Result<ServerSettings, String>;

    /// One row for every stored Codex provider turn with one of these native turn ids, to
    /// price requests whose rollout does not record the service tier.
    ///
    /// # Errors
    ///
    /// With the reason, when the stored threads cannot be read.
    fn codex_turns(&self, _native_turn_ids: &[String]) -> Result<Vec<CodexTurn>, String> {
        Ok(Vec::new())
    }

    /// One chat, or all of them, with the sessions that belong to it.
    ///
    /// # Errors
    ///
    /// With the reason, when the stored threads cannot be read.
    fn chats(&self, _only: Option<&ThreadId>) -> Result<Vec<Chat>, String> {
        Ok(Vec::new())
    }
}

/// A chat, and what its agents call the sessions of it and of its subagents.
#[derive(Debug, Clone)]
pub struct Chat {
    pub thread_id: ThreadId,
    pub title: String,
    pub sessions: Vec<String>,
    /// For a fork, when it was made: its session starts with a copy of what the other chat used.
    pub since_ms: Option<i64>,
    /// An agent works in it.
    pub busy: bool,
}

#[derive(Debug, Clone)]
pub struct CodexTurn {
    pub native_turn_id: String,
    /// The native thread of the turn's run attempt.
    pub native_thread_id: Option<String>,
    /// The model selection of the first `running` update of that attempt's run.
    pub selection: Option<ModelSelection>,
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Holds the caches.
    pub state_dir: PathBuf,
    /// Holds `usage-host-id`.
    pub base_dir: PathBuf,
    pub home_dir: PathBuf,
    pub host_name: String,
    /// What provider instances inherit.
    pub env: BTreeMap<String, String>,
    /// The folder the Antigravity account folders are in.
    pub antigravity_profiles: PathBuf,
    /// Addresses of the price table with the `accept` header each needs.
    pub rate_sources: Vec<(String, String)>,
}

impl Config {
    /// With this process's environment and the public price table.
    #[must_use]
    pub fn new(
        state_dir: PathBuf,
        base_dir: PathBuf,
        home_dir: PathBuf,
        host_name: String,
    ) -> Self {
        Self {
            antigravity_profiles: state_dir.join("providers").join("antigravity"),
            state_dir,
            base_dir,
            home_dir,
            host_name,
            env: std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                .collect(),
            rate_sources: RATE_SOURCES
                .iter()
                .map(|(url, accept)| ((*url).to_owned(), (*accept).to_owned()))
                .collect(),
        }
    }
}

struct Remembered {
    key: String,
    summary: UsageSummary,
    scanned_at_ms: i64,
}

#[derive(Default)]
struct Scans {
    cache: Option<ScanCache>,
    /// Goes up whenever the cache changes, so older summaries are not reused.
    version: u64,
    host_id: Option<String>,
}

struct Inner {
    config: Config,
    host: Arc<dyn Host>,
    rates: Arc<Rates>,
    /// Held for a whole scan: one runs at a time and the next one finds its files read.
    scans: Mutex<Scans>,
    summaries: Mutex<(u64, Vec<Remembered>)>,
}

/// The usage service. Clones share one cache.
#[derive(Clone)]
pub struct Usage {
    inner: Arc<Inner>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn error(reason: UsageReadErrorReason, detail: impl Into<String>) -> UsageReadError {
    UsageReadError {
        tag: lit::UsageReadError,
        reason,
        detail: detail.into(),
        cause: None,
    }
}

fn invalid_window(detail: impl Into<String>) -> UsageReadError {
    error(UsageReadErrorReason::InvalidWindow, detail)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, UsageReadError> {
    tokio::task::spawn_blocking(work).await.map_err(|_| {
        error(
            UsageReadErrorReason::ScanFailed,
            "The usage scan stopped unexpectedly.",
        )
    })
}

/// Runs `work` over `items` on a few threads and returns the results in order.
fn parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(READERS)
        .min(items.len());
    if threads <= 1 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let mut results: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else {
                            return done;
                        };
                        done.push((index, work(item)));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    results.sort_by_key(|result| result.0);
    results.into_iter().map(|result| result.1).collect()
}

/// A transcript folder as it is read, with its stable identity.
struct Source {
    format: Format,
    dir: PathBuf,
    volume_id: String,
    roots: Vec<PathBuf>,
}

/// What one folder contributes to a summary.
struct Scanned {
    provider: UsageProviderKind,
    dir: PathBuf,
    volume_id: String,
    message: Option<String>,
    partial: bool,
    contents: Contents,
}

enum Contents {
    Missing,
    /// Transcripts in the cache, in the order that decides which of two copies counts.
    Files(Vec<PathBuf>),
    Databases(Vec<Vec<antigravity::Found>>),
}

enum Outcome {
    /// Gone, not a file, or older than the window.
    Skip,
    Unchanged,
    Read(Box<Parsed>, u64, i64),
    Failed,
}

fn volume_id(dir: &Path) -> String {
    #[cfg(windows)]
    let id = file_id::get_low_res_file_id(dir);
    #[cfg(not(windows))]
    let id = file_id::get_file_id(dir);
    match id {
        Ok(file_id::FileId::Inode {
            device_id,
            inode_number,
        }) => format!("{device_id}:{inode_number}"),
        Ok(file_id::FileId::LowRes {
            volume_serial_number,
            file_index,
        }) => format!("{volume_serial_number}:{file_index}"),
        Ok(file_id::FileId::HighRes {
            volume_serial_number,
            file_id,
        }) => format!("{volume_serial_number}:{file_id}"),
        Err(_) => String::new(),
    }
}

/// The real path; for a folder that is gone, the one it had, or its parent's.
fn resolve_path(target: &Path, previous: Option<&Path>) -> PathBuf {
    if let Ok(real) = dunce::canonicalize(target) {
        return real;
    }
    if let Some(previous) = previous {
        return previous.to_path_buf();
    }
    match (target.parent(), target.file_name()) {
        (Some(parent), Some(name)) => dunce::canonicalize(parent)
            .map_or_else(|_| target.to_path_buf(), |parent| parent.join(name)),
        _ => target.to_path_buf(),
    }
}

fn read_file(cache: &ScanCache, path: &Path, format: Format, since_ms: i64) -> Outcome {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Outcome::Skip,
        Err(_) => return Outcome::Failed,
    };
    let mtime_ns = reader::mtime_ns(&metadata);
    // Opening a FIFO or device can block for ever.
    if !metadata.is_file() || mtime_ns < since_ms.saturating_mul(1_000_000) {
        return Outcome::Skip;
    }
    let size = metadata.len();
    let cached = cache.files.get(path);
    let same_parser = cached.filter(|cached| cached.format == format);
    if same_parser.is_some_and(|c| c.size == size && c.mtime_ns == mtime_ns) {
        return Outcome::Unchanged;
    }
    // Only a grown file is read from where it stopped; the same size with a new time, or
    // a smaller file, was rewritten.
    let previous = same_parser
        .filter(|cached| size > cached.size)
        .map(FileEntry::previous);
    match reader::read(path, format, previous) {
        Ok(parsed) => Outcome::Read(Box::new(parsed), size, mtime_ns),
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "transcript unread");
            Outcome::Failed
        }
    }
}

impl Usage {
    #[must_use]
    pub fn new(config: Config, host: Arc<dyn Host>) -> Self {
        let rates = Rates::new(
            config.state_dir.join("usage-model-rates.json"),
            config.rate_sources.clone(),
        );
        Self {
            inner: Arc::new(Inner {
                config,
                host,
                rates,
                scans: Mutex::default(),
                summaries: Mutex::default(),
            }),
        }
    }

    /// Usage in a window of days or hours. The work goes on when the caller stops waiting.
    ///
    /// # Errors
    ///
    /// For a window that is not one, or when the settings cannot be read.
    pub async fn summary(&self, input: UsageSummaryInput) -> Result<UsageSummary, UsageReadError> {
        let inner = Arc::clone(&self.inner);
        blocking(move || inner.summary(input)).await?
    }

    /// What a chat and its subagents have used since it began. While an agent works in it, only
    /// what was read before counts.
    ///
    /// # Errors
    ///
    /// When the settings or the chat cannot be read.
    pub async fn thread(&self, thread_id: ThreadId) -> Result<UsageThread, UsageReadError> {
        let inner = Arc::clone(&self.inner);
        blocking(move || inner.thread(thread_id)).await?
    }

    /// Fetches the price table again, unless it is less than a minute old.
    ///
    /// # Errors
    ///
    /// When the fetch thread stops unexpectedly.
    pub async fn refresh_rates(&self) -> Result<UsagePricing, UsageReadError> {
        let rates = Arc::clone(&self.inner.rates);
        blocking(move || {
            rates.ensure(true);
            rates.snapshot().pricing
        })
        .await
    }

    /// Records the usage of one `thread/sample` request.
    ///
    /// # Errors
    ///
    /// When the answer is not one, or the record cannot be written.
    pub fn record_sample(&self, sample: sample::Sample<'_>) -> Result<(), sample::SampleError> {
        sample::record(&self.inner.config.state_dir, sample)
    }
}

fn read_settings(host: &dyn Host) -> Result<ServerSettings, UsageReadError> {
    host.settings().map_err(|reason| {
        tracing::warn!(%reason, "usage could not read the settings");
        error(
            UsageReadErrorReason::ScanFailed,
            "Server settings could not be read.",
        )
    })
}

fn retention_cutoff(retention: &Retention, now: i64) -> i64 {
    match retention {
        Retention::Number(days) => {
            let days = i64::try_from(*days).unwrap_or(i64::MAX);
            (now.saturating_sub(days.saturating_mul(DAY_MS))).max(0)
        }
        _ => 0,
    }
}

fn revision(input: &UsageSummaryInput, summary: &UsageSummary) -> String {
    let payload = serde_json::to_vec(&(
        CONTRACT_VERSION,
        &input.time_zone,
        &input.since_day,
        &input.until_day,
        input.resolution.unwrap_or(UsageResolution::Day),
        &input.since_time,
        &input.until_time,
        &input.model_filter,
        &summary.buckets,
        &summary.threads,
    ))
    .unwrap_or_default();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(payload))
}

/// Who may be read, and where: the folders nobody has answered for.
fn access_requests(settings: &ServerSettings, places: &Places<'_>) -> Vec<UsageAccessRequest> {
    let providers = [
        (CLAUDE, UsageProviderKind::Claude),
        (CODEX, UsageProviderKind::Codex),
        (ANTIGRAVITY, UsageProviderKind::Antigravity),
    ];
    let mut requests = Vec::new();
    for (driver, provider) in providers {
        for instance in sources::instances(settings, driver, None) {
            let paths = places
                .directory(driver, &instance)
                .map_or_else(Vec::new, |d| {
                    d.roots
                        .iter()
                        .map(|root| root.to_string_lossy().into_owned())
                        .collect()
                });
            let (Ok(instance_id), Ok(driver)) = (
                ProviderInstanceId::new(instance.id),
                ProviderDriverKind::new(driver),
            ) else {
                continue;
            };
            requests.push(UsageAccessRequest {
                instance_id,
                driver,
                provider,
                paths,
            });
        }
    }
    requests
}

/// What to count.
struct Question<'a> {
    window: &'a Window,
    /// Around the window, wide enough for files whose time is a little off.
    start_ms: i64,
    end_ms: i64,
    filter: Option<&'a UsageModelFilter>,
    /// An answer without prices is better than one that waits.
    provisional: bool,
    chats: &'a [Chat],
    /// Only the chats count, and only their transcripts are looked at.
    alone: bool,
}

struct Counted {
    buckets: Vec<UsageBucket>,
    threads: Vec<UsageThread>,
    sources: Vec<UsageSource>,
    pricing: UsagePricing,
    /// Of the cache it was counted from.
    version: u64,
}

impl Inner {
    fn thread(&self, thread_id: ThreadId) -> Result<UsageThread, UsageReadError> {
        let settings = read_settings(self.host.as_ref())?;
        let chats = self.chats(Some(&thread_id))?;
        self.rates.ensure_saved();
        let question = Question {
            window: &Window::all(),
            start_ms: 0,
            end_ms: i64::MAX,
            filter: settings.usage_model_filter.as_ref(),
            provisional: false,
            chats: &chats,
            alone: true,
        };
        let counted = self.count(&settings, &self.places(), &question);
        Ok(counted.threads.into_iter().next().unwrap_or(UsageThread {
            thread_id,
            title: String::new(),
            models: Vec::new(),
        }))
    }

    fn chats(&self, only: Option<&ThreadId>) -> Result<Vec<Chat>, UsageReadError> {
        self.host.chats(only).map_err(|reason| {
            tracing::warn!(%reason, "usage could not read the chats");
            error(
                UsageReadErrorReason::ScanFailed,
                "The chats could not be read.",
            )
        })
    }

    fn places(&self) -> Places<'_> {
        Places {
            env: &self.config.env,
            home: &self.config.home_dir,
            state_dir: &self.config.state_dir,
        }
    }

    fn summary(&self, mut input: UsageSummaryInput) -> Result<UsageSummary, UsageReadError> {
        let if_revision = input.if_revision.take();
        input.model_filter = canonical_filter(input.model_filter.as_ref());
        let settings = read_settings(self.host.as_ref())?;
        let mut summary = self.read(&input, &settings)?;
        if if_revision.is_some() && if_revision == summary.revision {
            summary.buckets = Vec::new();
            summary.threads = None;
            summary.not_modified = Some(lit::True);
        }
        Ok(summary)
    }

    fn window(&self, input: &UsageSummaryInput) -> Result<Window, UsageReadError> {
        let (since, until) = (input.since_day.as_str(), input.until_day.as_str());
        if since > until {
            return Err(invalid_window(format!(
                "sinceDay '{since}' is after untilDay '{until}'"
            )));
        }
        let hours = if input.resolution == Some(UsageResolution::Hour) {
            let instant = |value: &Option<String>| value.as_deref().and_then(time::parse_ms);
            let (Some(from), Some(to)) = (instant(&input.since_time), instant(&input.until_time))
            else {
                return Err(invalid_window(
                    "Hourly usage requires valid sinceTime and untilTime instants",
                ));
            };
            if to <= from || to - from > DAY_MS {
                return Err(invalid_window(
                    "Hourly usage window must be greater than zero and at most 24 hours",
                ));
            }
            Some((from, to))
        } else {
            None
        };
        Ok(Window {
            zone: time::zone(&input.time_zone),
            since_day: time::day_number(since),
            until_day: time::day_number(until),
            hours,
        })
    }

    fn summary_key(
        &self,
        input: &UsageSummaryInput,
        settings: &ServerSettings,
        cache_version: u64,
    ) -> String {
        let mut input = input.clone();
        (input.provisional, input.max_stale_ms) = (None, None);
        serde_json::to_string(&(
            input,
            settings,
            self.rates.snapshot().version,
            cache_version,
        ))
        .unwrap_or_default()
    }

    fn remembered(
        &self,
        input: &UsageSummaryInput,
        settings: &ServerSettings,
        now: i64,
    ) -> Option<UsageSummary> {
        // A provisional read asks for a new look, however stale it may be.
        let provisional = input.provisional == Some(true);
        let max_stale = i64::try_from(input.max_stale_ms.filter(|_| !provisional)?).ok()?;
        if max_stale == 0 {
            return None;
        }
        let summaries = lock(&self.summaries);
        let key = self.summary_key(input, settings, summaries.0);
        let found = summaries
            .1
            .iter()
            .find(|held| held.key == key && now - held.scanned_at_ms <= max_stale)?;
        Some(UsageSummary {
            scan_duration_ms: 0,
            ..found.summary.clone()
        })
    }

    fn read(
        &self,
        input: &UsageSummaryInput,
        settings: &ServerSettings,
    ) -> Result<UsageSummary, UsageReadError> {
        let window = self.window(input)?;
        let started = time::now_ms();
        let Some(first_day) = time::parse_ms(&format!("{}T00:00:00Z", input.since_day.as_str()))
        else {
            return Err(invalid_window(format!(
                "sinceDay '{}' is not a valid date",
                input.since_day.as_str()
            )));
        };
        self.rates.ensure_saved();
        if let Some(summary) = self.remembered(input, settings, started) {
            return Ok(summary);
        }

        let window_start = window.hours.map_or(first_day, |hours| hours.0) - MTIME_SLACK_MS;
        let window_end = window.hours.map_or_else(
            || {
                time::parse_ms(&format!("{}T00:00:00Z", input.until_day.as_str()))
                    .unwrap_or(first_day)
                    + DAY_MS
                    + MTIME_SLACK_MS
            },
            |hours| hours.1,
        );
        let places = self.places();
        let chats = if input.by_thread == Some(true) {
            self.chats(None)?
        } else {
            Vec::new()
        };
        let question = Question {
            window: &window,
            start_ms: window_start,
            end_ms: window_end,
            filter: input.model_filter.as_ref(),
            provisional: input.provisional == Some(true),
            chats: &chats,
            alone: false,
        };
        let counted = self.count(settings, &places, &question);

        let mut summary = UsageSummary {
            contract_version: f64::from(CONTRACT_VERSION),
            read_at: time::iso(time::now_ms()),
            time_zone: input.time_zone.clone(),
            since_day: input.since_day.clone(),
            until_day: input.until_day.clone(),
            buckets: counted.buckets,
            sources: counted.sources,
            pricing: counted.pricing,
            scan_duration_ms: u64::try_from(time::now_ms() - started).unwrap_or(0),
            model_filter: input.model_filter.clone(),
            access_requests: Some(access_requests(settings, &places)),
            revision: None,
            not_modified: None,
            threads: (input.by_thread == Some(true)).then_some(counted.threads),
        };
        summary.revision = Some(revision(input, &summary));
        self.remember(input, settings, &summary, counted.version, started);
        Ok(summary)
    }

    /// Reads what is new of the allowed accounts and adds it up.
    fn count(
        &self,
        settings: &ServerSettings,
        places: &Places<'_>,
        question: &Question<'_>,
    ) -> Counted {
        let Question {
            window,
            start_ms,
            end_ms,
            ..
        } = *question;
        let cutoff = retention_cutoff(&settings.usage_history_retention_days, time::now_ms());
        let chats = Chats::new(question.chats, question.alone);
        let only: Option<Vec<&str>> = question.alone.then(|| {
            let still = question.chats.iter().filter(|chat| !chat.busy);
            let sessions = still.flat_map(|chat| &chat.sessions);
            sessions.map(String::as_str).collect()
        });
        let only = only.as_deref();
        // Without a granted account nothing needs a price, so a first look does not wait
        // for the network.
        let allowed = [CLAUDE, CODEX, ANTIGRAVITY].iter().any(|driver| {
            !sources::instances(settings, driver, Some(ProviderUsageAccess::Allowed)).is_empty()
        });

        let mut scans = lock(&self.scans);
        let cache_path = self.config.state_dir.join(cache::FILE_NAME);
        let mut cache = scans
            .cache
            .take()
            .unwrap_or_else(|| ScanCache::load(&cache_path));
        let host_id = scans.host_id.get_or_insert_with(|| self.host_id()).clone();

        let mut scanned = std::thread::scope(|scope| {
            if allowed || !question.provisional {
                scope.spawn(|| self.rates.ensure(false));
            }
            let dirs = self.resolve_dirs(&mut cache, settings, places, cutoff);
            let mut scanned: Vec<Scanned> = dirs
                .iter()
                .map(|source| scan_dir(&mut cache, source, start_ms, only))
                .collect();
            scanned.extend(
                self.scan_antigravity(&mut cache, settings, places, start_ms, cutoff, only),
            );
            scanned
        });
        add_deleted(&cache, &mut scanned, start_ms.max(cutoff));
        if question.alone {
            keep_files_of(&chats, &cache, &mut scanned);
        }
        self.resolve_tiers(&mut cache, &scanned, start_ms, end_ms);

        let overrides = pricing::override_rates(&settings.usage_price_overrides);
        let aliases = resolve_aliases(&settings.usage_model_aliases);
        {
            let none = pricing::RateTable::new();
            let prices = Prices {
                rates: &none,
                overrides: &overrides,
                aliases: &aliases,
            };
            let models = models(&cache, &scanned, window);
            let names: HashSet<String> = models
                .iter()
                .filter_map(|(provider, model)| prices.rate_name(*provider, model))
                .collect();
            self.rates.ensure_listed(names.iter().map(String::as_str));
        }
        let rates = self.rates.snapshot();
        let prices = Prices {
            rates: &rates.table,
            overrides: &overrides,
            aliases: &aliases,
        };
        let aggregator = Aggregator::new(window, &prices, question.filter, &chats);
        let (buckets, threads, sources) = add_up(&cache, &scanned, window, aggregator, &host_id);

        // Do not prune with a retention period the user has just changed.
        let unchanged = self.host.settings().is_ok_and(|now| {
            now.usage_history_retention_days == settings.usage_history_retention_days
        });
        if unchanged && !question.alone {
            let before = cache.files.len();
            cache
                .files
                .retain(|_, entry| entry.mtime_ns / 1_000_000 >= cutoff);
            cache.dirty |= cache.files.len() != before;
        }
        // One file holds what was read of all transcripts: too much to write for every turn.
        if cache.dirty && !question.alone {
            scans.version += 1;
            if let Err(error) = cache.save(&cache_path) {
                tracing::warn!(%error, "could not save the usage scan cache");
            }
        }
        scans.cache = Some(cache);
        Counted {
            buckets,
            threads,
            sources,
            pricing: rates.pricing,
            version: scans.version,
        }
    }

    /// Keeps a complete summary for reads that accept a slightly old one.
    fn remember(
        &self,
        input: &UsageSummaryInput,
        settings: &ServerSettings,
        summary: &UsageSummary,
        cache_version: u64,
        scanned_at_ms: i64,
    ) {
        let waiting = summary
            .access_requests
            .as_ref()
            .is_some_and(|r| !r.is_empty());
        let incomplete = summary.sources.iter().any(|source| {
            matches!(
                source.status,
                UsageSourceStatus::Partial | UsageSourceStatus::Failed
            )
        });
        let mut summaries = lock(&self.summaries);
        summaries.0 = cache_version;
        if waiting || incomplete {
            return;
        }
        let key = self.summary_key(input, settings, cache_version);
        summaries.1.retain(|held| held.key != key);
        summaries.1.push(Remembered {
            key,
            summary: summary.clone(),
            scanned_at_ms,
        });
        if summaries.1.len() > SUMMARIES_KEPT {
            summaries.1.remove(0);
        }
    }

    /// A stable name for this computer, so clients can tell two servers on it apart from two
    /// computers.
    fn host_id(&self) -> String {
        let path = self.config.base_dir.join("usage-host-id");
        if !path.exists() {
            let temporary = self
                .config
                .base_dir
                .join(format!("usage-host-id.{}", std::process::id()));
            let published = std::fs::create_dir_all(&self.config.base_dir)
                .and_then(|()| std::fs::write(&temporary, format!("{}\n", self.config.host_name)))
                // Publish complete contents without replacing another initializer's name.
                .and_then(|()| std::fs::hard_link(&temporary, &path));
            if let Err(error) = published
                && error.kind() != std::io::ErrorKind::AlreadyExists
            {
                tracing::warn!(%error, "could not save the usage host id");
            }
            let _ = std::fs::remove_file(&temporary);
        }
        std::fs::read_to_string(path)
            .ok()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| self.config.host_name.clone())
    }

    /// The folders of the allowed accounts, each listed once however many accounts share it.
    fn resolve_dirs(
        &self,
        cache: &mut ScanCache,
        settings: &ServerSettings,
        places: &Places<'_>,
        cutoff: i64,
    ) -> Vec<Source> {
        let mut dirs: Vec<Source> = Vec::new();
        let mut seen_roots: HashSet<(Format, PathBuf)> = HashSet::new();
        let mut by_dir: HashMap<(Format, PathBuf), usize> = HashMap::new();
        let allowed = Some(ProviderUsageAccess::Allowed);
        for driver in [CLAUDE, CODEX] {
            for instance in sources::instances(settings, driver, allowed) {
                let Some(found) = places.directory(driver, &instance) else {
                    continue;
                };
                let format = found.format;
                let source_key = (format, found.dir.clone());
                let previous = cache.sources.get(&source_key);
                let dir = resolve_path(&found.dir, previous.map(|p| p.dir.as_path()));
                let resolved: Vec<(PathBuf, PathBuf)> = found
                    .roots
                    .iter()
                    .map(|root| {
                        let real = if *root == found.dir {
                            dir.clone()
                        } else {
                            let held = previous
                                .and_then(|p| p.roots.iter().find(|(from, _)| from == root));
                            resolve_path(root, held.map(|(_, real)| real.as_path()))
                        };
                        (root.clone(), real)
                    })
                    .collect();
                let mut roots: Vec<PathBuf> = Vec::new();
                for (_, real) in &resolved {
                    if !roots.contains(real) {
                        roots.push(real.clone());
                    }
                }
                let current = volume_id(&dir);
                let same_dir = previous.filter(|p| p.dir == dir);
                // A replaced folder keeps its identity while history of the old one counts.
                let keep = same_dir.is_some_and(|p| {
                    current.is_empty()
                        || (!p.volume_id.is_empty()
                            && p.volume_id != current
                            && cache.files.iter().any(|(path, entry)| {
                                entry.format == format
                                    && entry.mtime_ns / 1_000_000 >= cutoff
                                    && (entry.all_records().next().is_some()
                                        || !entry.malformed.is_empty())
                                    && roots.iter().any(|root| path.starts_with(root))
                            }))
                });
                let volume_id = same_dir
                    .filter(|p| keep && !p.volume_id.is_empty())
                    .map_or(current, |p| p.volume_id.clone());
                let remembered = CachedSource {
                    dir: dir.clone(),
                    volume_id: volume_id.clone(),
                    roots: resolved,
                };
                if previous != Some(&remembered) {
                    cache.sources.insert(source_key, remembered);
                    cache.dirty = true;
                }
                roots.retain(|root| seen_roots.insert((format, root.clone())));
                // Homes can share the active folder yet keep separate archives.
                if let Some(&shared) = by_dir.get(&(format, dir.clone())) {
                    dirs[shared].roots.extend(roots);
                } else if !roots.is_empty() {
                    by_dir.insert((format, dir.clone()), dirs.len());
                    dirs.push(Source {
                        format,
                        dir,
                        volume_id,
                        roots,
                    });
                }
            }
        }
        dirs
    }

    fn scan_antigravity(
        &self,
        cache: &mut ScanCache,
        settings: &ServerSettings,
        places: &Places<'_>,
        window_start: i64,
        cutoff: i64,
        only: Option<&[&str]>,
    ) -> Vec<Scanned> {
        let allowed = sources::instances(settings, ANTIGRAVITY, Some(ProviderUsageAccess::Allowed));
        // No allowed account means nothing to count, not even the profiles of this app.
        if allowed.is_empty() {
            return Vec::new();
        }
        let home = &self.config.home_dir;
        let profile = |id: &str| {
            self.config
                .antigravity_profiles
                .join(sources::folder_name(id))
        };
        let mut roots = Vec::new();
        for instance in &allowed {
            let env = sources::environment(instance, places.env, home);
            let configured: Vec<PathBuf> = sources::variable(&env, "ANTIGRAVITY_DATA_DIR")
                .into_iter()
                .flat_map(|value| value.split(','))
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| sources::expand_home(value, home))
                .collect();
            if configured.is_empty() {
                let gemini = home.join(".gemini");
                roots.extend(
                    [
                        "antigravity",
                        "antigravity-cli",
                        "antigravity-ide",
                        "antigravity-backup",
                    ]
                    .map(|name| gemini.join(name)),
                );
                roots.push(home.join(".config").join("antigravity"));
            } else {
                roots.extend(configured);
            }
        }
        for instance in &allowed {
            roots.push(profile(instance.id).join("antigravity-acp"));
        }
        // Profiles of removed accounts keep their history; those switched off stay unread.
        let unread: HashSet<PathBuf> = settings
            .provider_instances
            .iter()
            .filter(|(_, config)| config.driver.as_str() == ANTIGRAVITY)
            .filter(|(id, _)| !allowed.iter().any(|i| i.id == id.as_str()))
            // Older folders are named by a hash of the id.
            .flat_map(|(id, _)| {
                let hashed = Sha256::digest(id.as_str());
                let hashed: String = hashed.iter().map(|byte| format!("{byte:02x}")).collect();
                [
                    profile(id.as_str()),
                    self.config.antigravity_profiles.join(hashed),
                ]
            })
            .collect();
        let entries = std::fs::read_dir(&self.config.antigravity_profiles);
        let mut left: Vec<PathBuf> = entries
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.is_dir() && !unread.contains(path))
            .collect();
        left.sort();
        roots.extend(left.into_iter().map(|path| path.join("antigravity-acp")));

        let mut dirs: Vec<PathBuf> = Vec::new();
        for root in roots {
            let root = sources::absolute(&root);
            let root = dunce::canonicalize(&root).unwrap_or(root);
            let nested = root.join("conversations");
            let dir = if nested.exists() { nested } else { root };
            let dir = dunce::canonicalize(&dir).unwrap_or(dir);
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        let (folders, changed) =
            antigravity::scan(&mut cache.antigravity, &dirs, window_start, cutoff, only);
        cache.dirty |= changed;
        folders
            .into_iter()
            .map(|folder| Scanned {
                provider: UsageProviderKind::Antigravity,
                volume_id: volume_id(&folder.dir),
                dir: folder.dir,
                partial: folder.failed,
                message: folder
                    .failed
                    .then(|| "Some Antigravity history could not be read.".to_owned()),
                contents: folder.files.map_or(Contents::Missing, Contents::Databases),
            })
            .collect()
    }

    /// Prices Codex requests by the service tier their thread ran with, when the rollout
    /// does not say.
    fn resolve_tiers(&self, cache: &mut ScanCache, scanned: &[Scanned], start: i64, end: i64) {
        let paths = || {
            scanned
                .iter()
                .filter(|s| s.provider == UsageProviderKind::Codex)
                .filter_map(|s| match &s.contents {
                    Contents::Files(files) => Some(files),
                    _ => None,
                })
                .flatten()
        };
        let pending =
            |record: &Record| record.turn != 0 && record.at_ms >= start && record.at_ms < end;
        let mut turns: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        for entry in paths().filter_map(|path| cache.files.get(path)) {
            for record in entry.all_records().filter(|r| pending(r)) {
                let turn = name(&entry.strings, record.turn);
                if seen.insert(turn) {
                    turns.push(turn.to_owned());
                }
            }
        }
        if turns.is_empty() {
            return;
        }
        let rows = self.host.codex_turns(&turns).unwrap_or_else(|reason| {
            tracing::warn!(%reason, "could not read historical Codex usage tiers");
            Vec::new()
        });
        // A turn id on two rows says nothing.
        let mut by_turn: HashMap<&str, Option<&CodexTurn>> = HashMap::new();
        for row in &rows {
            by_turn
                .entry(&row.native_turn_id)
                .and_modify(|held| *held = None)
                .or_insert(Some(row));
        }
        for path in paths() {
            let Some(entry) = cache.files.get_mut(path) else {
                continue;
            };
            let strings = &entry.strings;
            for record in entry.records.iter_mut().chain(&mut entry.tail) {
                if !pending(record) {
                    continue;
                }
                let turn = by_turn.get(name(strings, record.turn)).copied().flatten();
                let speed = turn.and_then(|turn| {
                    let session = name(strings, record.session);
                    tier(turn, session, name(strings, record.model))
                });
                if let Some(speed) = speed {
                    record.speed = speed;
                    record.turn = 0;
                    cache.dirty = true;
                }
            }
        }
    }
}

fn tier(turn: &CodexTurn, session: &str, model: &str) -> Option<Speed> {
    if turn.native_thread_id.as_deref() != Some(session) {
        return None;
    }
    let selection = turn.selection.as_ref().filter(|s| s.model == model)?;
    let mut tier = None;
    for option in selection.options.iter().flat_map(|options| &options.0) {
        if option.id == "serviceTier" {
            let ProviderOptionSelectionValue::Text(value) = &option.value else {
                return None;
            };
            tier.get_or_insert(value.as_str());
        }
    }
    match tier {
        Some("fast" | "priority") => Some(Speed::Fast),
        Some("ultrafast") => Some(Speed::Ultrafast),
        None | Some("default" | "standard") => Some(Speed::Standard),
        Some(_) => None,
    }
}

/// Walks one transcript folder and reads what changed, or with `only` what changed of these
/// sessions: their files, or the folders of their subagents, have their names.
fn scan_dir(
    cache: &mut ScanCache,
    source: &Source,
    window_start: i64,
    only: Option<&[&str]>,
) -> Scanned {
    let provider = match source.format {
        Format::Claude => UsageProviderKind::Claude,
        Format::Codex => UsageProviderKind::Codex,
    };
    let mut scanned = Scanned {
        provider,
        dir: source.dir.clone(),
        volume_id: source.volume_id.clone(),
        message: None,
        partial: false,
        contents: Contents::Missing,
    };
    // A folder that cannot even be looked at counts as present, so the walk reports it.
    let exists = |root: &PathBuf| root.try_exists().unwrap_or(true);
    let present: Vec<PathBuf> = source.roots.iter().filter(|r| exists(r)).cloned().collect();
    if present.is_empty() {
        return scanned;
    }
    let listing = match only {
        Some([]) => reader::Listing::default(),
        Some(sessions) => {
            let mut listing = reader::walk(&present);
            listing.files.retain(|path| {
                let path = path.to_string_lossy();
                sessions.iter().any(|session| path.contains(session))
            });
            listing
        }
        None => reader::walk(&present),
    };
    let outcomes = parallel(&listing.files, |path| {
        read_file(cache, path, source.format, window_start)
    });
    let mut unread = listing.failed;
    let mut files = Vec::new();
    let mut archives = Vec::new();
    for (path, outcome) in listing.files.iter().zip(outcomes) {
        match outcome {
            Outcome::Skip => continue,
            Outcome::Unchanged => {}
            Outcome::Read(parsed, size, mtime_ns) => {
                let slot = cache.files.entry(path.clone());
                let previous = match slot {
                    indexmap::map::Entry::Occupied(mut held) => {
                        let previous = std::mem::take(held.get_mut());
                        held.insert(FileEntry::new(
                            Some(previous),
                            *parsed,
                            size,
                            mtime_ns,
                            source.format,
                        ));
                        None
                    }
                    indexmap::map::Entry::Vacant(free) => Some((free, parsed)),
                };
                if let Some((free, parsed)) = previous {
                    free.insert(FileEntry::new(None, *parsed, size, mtime_ns, source.format));
                }
                cache.dirty = true;
            }
            // What an earlier read found still counts.
            Outcome::Failed => {
                unread += 1;
                if !cache.files.contains_key(path) {
                    continue;
                }
                files.push(path.clone());
                continue;
            }
        }
        if reader::is_archive(path) {
            archives.push(path.clone());
        }
        files.push(path.clone());
    }
    // A rollout that was compressed must not count twice.
    let live: HashSet<&PathBuf> = files.iter().collect();
    for archive in archives {
        let original = archive.with_extension("");
        if !live.contains(&original) && cache.files.shift_remove(&original).is_some() {
            cache.dirty = true;
        }
    }
    // The first root holds the active transcripts; the others alone are not complete.
    let primary_missing = source.roots.first().is_some_and(|root| !exists(root));
    if unread > 0 {
        scanned.partial = true;
        scanned.message = Some(format!(
            "{unread} transcript path(s) could not be read; usage may be incomplete."
        ));
    } else if primary_missing {
        scanned.partial = true;
        scanned.message =
            Some("Active transcript directory is missing; usage may be incomplete.".to_owned());
    }
    scanned.contents = Contents::Files(files);
    scanned
}

/// Deleted transcripts keep counting from the cache, after the ones still there.
fn add_deleted(cache: &ScanCache, scanned: &mut [Scanned], since_ms: i64) {
    let live: HashSet<PathBuf> = scanned
        .iter()
        .filter_map(|s| match &s.contents {
            Contents::Files(files) => Some(files),
            _ => None,
        })
        .flatten()
        .cloned()
        .collect();
    let mut claimed: HashSet<&Path> = HashSet::new();
    for source in scanned {
        let format = match source.provider {
            UsageProviderKind::Claude => Format::Claude,
            UsageProviderKind::Codex => Format::Codex,
            UsageProviderKind::Antigravity => continue,
        };
        let Some(remembered) = cache
            .sources
            .iter()
            .find(|(key, held)| key.0 == format && held.dir == source.dir)
        else {
            continue;
        };
        let roots: Vec<&PathBuf> = cache
            .sources
            .iter()
            .filter(|(key, held)| key.0 == format && held.dir == remembered.1.dir)
            .flat_map(|(_, held)| held.roots.iter().map(|(_, real)| real))
            .collect();
        let deleted: Vec<PathBuf> = cache
            .files
            .iter()
            .filter(|(path, entry)| {
                entry.format == format
                    && entry.mtime_ns / 1_000_000 >= since_ms
                    && !live.contains(*path)
                    && roots.iter().any(|root| path.starts_with(root))
                    && claimed.insert(path.as_path())
            })
            .map(|(path, _)| path.clone())
            .collect();
        if deleted.is_empty() {
            continue;
        }
        match &mut source.contents {
            Contents::Files(files) => files.extend(deleted),
            contents => *contents = Contents::Files(deleted),
        }
    }
}

/// Leaves the files in which one of the chats has a session.
fn keep_files_of(chats: &Chats<'_>, cache: &ScanCache, scanned: &mut [Scanned]) {
    for source in scanned {
        if let Contents::Files(files) = &mut source.contents {
            files.retain(|path| {
                let entry = cache.files.get(path);
                entry.is_some_and(|entry| entry.strings.iter().any(|name| chats.holds(name)))
            });
        }
    }
}

/// Records of one file that the window keeps. A keyed copy outside the window still claims
/// its key, so a later copy is not counted.
fn kept<'a>(entry: &'a FileEntry, window: &'a Window) -> impl Iterator<Item = &'a Record> + Clone {
    entry
        .all_records()
        .filter(move |record| record.key != 0 || window.contains(record.at_ms))
}

fn models<'a>(
    cache: &'a ScanCache,
    scanned: &'a [Scanned],
    window: &'a Window,
) -> HashSet<(UsageProviderKind, &'a str)> {
    let mut models = HashSet::new();
    for source in scanned {
        match &source.contents {
            Contents::Missing => {}
            Contents::Files(files) => {
                for entry in files.iter().filter_map(|path| cache.files.get(path)) {
                    let mut last = u32::MAX;
                    for record in kept(entry, window) {
                        if record.model != last {
                            last = record.model;
                            models.insert((source.provider, name(&entry.strings, last)));
                        }
                    }
                }
            }
            Contents::Databases(files) => {
                for found in files.iter().flatten() {
                    models.insert((source.provider, found.model.as_str()));
                }
            }
        }
    }
    models
}

/// Sessions of Codex that two files hold: a rollout that moved leaves a copy in both places.
fn shared_sessions<'a>(cache: &'a ScanCache, scanned: &'a [Scanned]) -> HashSet<&'a str> {
    let mut first: HashMap<&str, &Path> = HashMap::new();
    let mut shared = HashSet::new();
    for source in scanned {
        let Contents::Files(files) = &source.contents else {
            continue;
        };
        if source.provider != UsageProviderKind::Codex {
            continue;
        }
        for path in files {
            let Some(entry) = cache.files.get(path) else {
                continue;
            };
            let mut last = 0;
            for record in entry.all_records() {
                if record.session == last {
                    continue;
                }
                last = record.session;
                let session = name(&entry.strings, last);
                if !session.is_empty() && *first.entry(session).or_insert(path) != path.as_path() {
                    shared.insert(session);
                }
            }
        }
    }
    shared
}

fn add_up<'a>(
    cache: &'a ScanCache,
    scanned: &'a [Scanned],
    window: &Window,
    mut aggregator: Aggregator<'a>,
    host_id: &str,
) -> (Vec<UsageBucket>, Vec<UsageThread>, Vec<UsageSource>) {
    let paths: Vec<String> = scanned
        .iter()
        .map(|source| source.dir.to_string_lossy().into_owned())
        .collect();
    let shared = shared_sessions(cache, scanned);
    let mut sources = Vec::new();
    for (index, source) in scanned.iter().enumerate() {
        let (mut scanned_files, mut skipped_files, mut malformed) = (0, 0, 0);
        let mut sessions: HashSet<&str> = HashSet::new();
        match &source.contents {
            Contents::Missing => {}
            Contents::Files(files) => {
                for entry in files.iter().filter_map(|path| cache.files.get(path)) {
                    let bad = entry
                        .malformed
                        .iter()
                        .filter(|at| window.contains(**at))
                        .count();
                    malformed += bad;
                    let mut records = kept(entry, window).peekable();
                    if records.peek().is_none() {
                        skipped_files += u64::from(bad > 0);
                        continue;
                    }
                    scanned_files += 1;
                    let mut occurrences: HashMap<(u32, i64, u32, [u32; 5]), u32> = HashMap::new();
                    for record in records {
                        let session = name(&entry.strings, record.session);
                        let model = name(&entry.strings, record.model);
                        let mut key = record.key;
                        if source.provider == UsageProviderKind::Codex && shared.contains(session) {
                            // Copies in two files count once; equal requests within one
                            // file each count.
                            let t = record.totals;
                            let totals = [
                                t.uncached,
                                t.cached,
                                t.cache_creation,
                                t.output,
                                t.reasoning,
                            ];
                            let seen = occurrences
                                .entry((record.session, record.at_ms, record.model, totals))
                                .or_insert(0);
                            *seen += 1;
                            key = records::key(&[
                                "shared",
                                session,
                                model,
                                &format!("{} {totals:?} {seen}", record.at_ms),
                            ]);
                        }
                        let view = View {
                            provider: source.provider,
                            at_ms: record.at_ms,
                            model,
                            session,
                            totals: record.totals,
                            cache_creation_1h: record.cache_creation_1h,
                            cost: record.cost,
                            speed: record.speed,
                            key,
                        };
                        if aggregator.add(view, index) && !session.is_empty() {
                            sessions.insert(session);
                        }
                    }
                }
            }
            Contents::Databases(files) => {
                for found in files.iter().filter(|found| !found.is_empty()) {
                    scanned_files += 1;
                    for record in found {
                        let view = View {
                            provider: source.provider,
                            at_ms: record.at_ms,
                            model: &record.model,
                            session: &record.session,
                            totals: record.totals,
                            cache_creation_1h: 0,
                            cost: None,
                            speed: Speed::Standard,
                            key: record.key,
                        };
                        if aggregator.add(view, index) && !record.session.is_empty() {
                            sessions.insert(&record.session);
                        }
                    }
                }
            }
        }
        let missing = matches!(source.contents, Contents::Missing);
        let status = if missing && scanned_files == 0 {
            UsageSourceStatus::Missing
        } else if source.partial || malformed > 0 {
            UsageSourceStatus::Partial
        } else {
            UsageSourceStatus::Ok
        };
        let mut message = source
            .message
            .clone()
            .or_else(|| missing.then(|| "No transcript directory on this environment.".to_owned()));
        if malformed > 0 {
            let warning = format!(
                "{malformed} malformed or inconsistent usage record(s) were skipped; usage may be incomplete."
            );
            message = Some(match message {
                Some(message) => format!("{message} {warning}"),
                None => warning,
            });
        }
        sources.push(UsageSource {
            fingerprint: UsageSourceFingerprint {
                host_id: host_id.to_owned(),
                provider: source.provider,
                resolved_home_path: paths[index].clone(),
                volume_id: source.volume_id.clone(),
            },
            status,
            scanned_files,
            skipped_files,
            malformed_records: malformed as u64,
            distinct_sessions: sessions.len() as u64,
            message,
        });
    }
    let (buckets, threads) = aggregator.finish(&paths);
    (buckets, threads, sources)
}
