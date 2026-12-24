//! The Usage page: what the servers counted in a stretch of time, and the limits of the accounts.
//!
//! `vanish-client` adds up and decides what is said. Here the servers are asked, and what they
//! said is kept while the app runs, so that coming back to the page shows it at once.

mod shown;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nsh_core::prelude::*;
use vanish_client::contracts::{
    Empty, ProviderConsumeResetCreditInput, ProviderConsumeResetCreditOutcome, ProviderInstanceId,
    ServerRefreshProvidersInput, ServerUpdateSettingsInput, UsageProviderKind, UsageSummary,
    UsageSummaryInput, methods,
};
use vanish_client::usage::{self as told, Asked, Clock, Reading, Shown, Window};
use vanish_client::{Client, Phase, ServerConfig, ServerKey};

use crate::live::{self, Listening, LiveValue};
use shown::{UsageFilter, UsageLimits, UsagePrice, UsagePriceProblem, UsageReport};

/// What the nshm exports for usage.
pub fn register(registry: &mut Registry) {
    registry.module::<Usage>().class::<UsageView>();
}

/// An answer is shown this long before a server is asked again.
const FRESH: Duration = Duration::from_secs(120);
/// How old a scan a server may answer with, in milliseconds.
const MAX_STALE: u64 = 60_000;
/// How long the providers are left alone after they were asked for their limits.
const LIMITS_REST: Duration = Duration::from_secs(300);

thread_local! {
    static DESK: Rc<Desk> = Rc::default();
}

fn desk() -> Rc<Desk> {
    DESK.with(Rc::clone)
}

/// A server's answer for a number of days.
type Place = (ServerKey, u32);

#[derive(Default)]
struct Kept {
    /// What it was asked for last, and with which settings.
    window: Option<Window>,
    config: Option<Arc<ServerConfig>>,
    summary: Option<Arc<UsageSummary>>,
    error: Option<String>,
    asking: bool,
    /// Ask once more after this, from the start or not.
    again: Option<bool>,
}

/// Everything the servers said, and who shows it.
#[derive(Default)]
struct Desk {
    filter: RefCell<UsageFilter>,
    windows: RefCell<HashMap<u32, (Window, Instant)>>,
    kept: RefCell<HashMap<Place, Kept>>,
    limits: RefCell<Asked>,
    limits_at: RefCell<HashMap<ServerKey, Instant>>,
    views: RefCell<Vec<Weak<Parts>>>,
}

struct Parts {
    report: LiveValue<UsageReport>,
    limits: LiveValue<UsageLimits>,
}

fn clock(filter: &UsageFilter) -> Clock {
    if filter.hour12 {
        Clock::Twelve
    } else {
        Clock::TwentyFour
    }
}

fn picked(filter: &UsageFilter) -> Option<Vec<ServerKey>> {
    let servers = filter.servers.as_ref()?;
    Some(servers.iter().map(ServerKey::new).collect())
}

impl Desk {
    /// The time the page is about. It moves on when it is old or when everything is asked anew.
    fn window(&self, days: u32, anew: bool) -> Window {
        let mut windows = self.windows.borrow_mut();
        let known = windows
            .get(&days)
            .filter(|(_, at)| !anew && at.elapsed() < FRESH);
        if let Some((window, _)) = known {
            return window.clone();
        }
        let window = Window::now(days);
        windows.insert(days, (window.clone(), Instant::now()));
        window
    }

    fn tell(&self) {
        let views: Vec<_> = {
            let mut views = self.views.borrow_mut();
            views.retain(|view| view.strong_count() > 0);
            views.iter().filter_map(Weak::upgrade).collect()
        };
        for view in views {
            view.report.refresh();
            view.limits.refresh();
        }
    }

    /// Asks the picked servers for what is missing or old, or for everything.
    fn read(self: &Rc<Self>, anew: bool) {
        let Some(client) = live::client() else { return };
        let filter = self.filter.borrow().clone();
        let picked = picked(&filter);
        let picked = |key: &ServerKey| picked.as_ref().is_none_or(|picked| picked.contains(key));
        let window = (!filter.limits).then(|| self.window(filter.days, anew));
        for server in client
            .servers()
            .into_iter()
            .filter(|server| picked(&server.key))
        {
            let connected = server.connection.phase == Phase::Connected;
            match &window {
                Some(window) => self.count(
                    &server.key,
                    filter.days,
                    window,
                    server.config.as_ref(),
                    connected,
                    anew,
                ),
                None if connected => self.ask_limits(&server.key, anew),
                None => {}
            }
        }
        self.tell();
    }

    fn count(
        self: &Rc<Self>,
        server: &ServerKey,
        days: u32,
        window: &Window,
        config: Option<&Arc<ServerConfig>>,
        connected: bool,
        anew: bool,
    ) {
        let place = (server.clone(), days);
        let mut all = self.kept.borrow_mut();
        let kept = all.entry(place.clone()).or_default();
        if !connected {
            // It is asked again once it is back.
            kept.window = None;
            kept.error = None;
            return;
        }
        let alike = match (&kept.config, config) {
            (Some(before), Some(now)) => {
                Arc::ptr_eq(before, now) || told::counts_alike(before, now)
            }
            (None, None) => true,
            _ => false,
        };
        if alike && !anew && kept.window.as_ref() == Some(window) {
            return;
        }
        kept.window = Some(window.clone());
        kept.config = config.cloned();
        if kept.asking {
            kept.again = Some(anew || kept.again.unwrap_or(false));
            return;
        }
        kept.asking = true;
        drop(all);
        live::keep_running(self.clone().ask(place, window.clone(), anew));
    }

    async fn ask(self: Rc<Self>, place: Place, mut window: Window, mut anew: bool) {
        loop {
            let error = self.follow(&place, &window, anew).await.err();
            let next = {
                let mut all = self.kept.borrow_mut();
                let kept = all.entry(place.clone()).or_default();
                kept.error = error;
                let next = kept.again.take().zip(kept.window.clone());
                kept.asking = next.is_some();
                next
            };
            self.tell();
            let Some((from_the_start, later)) = next else {
                return;
            };
            (window, anew) = (later, from_the_start);
        }
    }

    /// First what the server knows already, then what it finds when it looks again.
    async fn follow(&self, place: &Place, window: &Window, anew: bool) -> Result<(), String> {
        let server = &place.0;
        let mut input = window.input().map_err(|error| error.to_string())?;
        let known = self.look(place, |kept| (kept.summary.is_some(), kept.config.clone()));
        let (has_answer, config) = known.unwrap_or_default();
        input.model_filter = config.and_then(|config| config.settings.usage_model_filter.clone());
        if anew {
            // Without new prices the server goes on with those it has.
            let rates = live::command(|client| {
                client.call::<methods::ServerRefreshUsageRates>(server.clone(), &Empty::default())
            });
            drop(rates.await);
        } else {
            input.max_stale_ms = Some(MAX_STALE);
        }
        if !anew && !has_answer {
            let quick = UsageSummaryInput {
                provisional: Some(true),
                ..input.clone()
            };
            // An older server does not know this question.
            if let Ok(true) = self.ask_once(place, quick).await {
                return Ok(());
            }
        }
        if self.ask_once(place, input.clone()).await? {
            return Ok(());
        }
        input.await_refresh = Some(true);
        // What is there is better than an error about the rest.
        drop(self.ask_once(place, input).await);
        Ok(())
    }

    fn look<T>(&self, place: &Place, look: impl FnOnce(&Kept) -> T) -> Option<T> {
        self.kept.borrow().get(place).map(look)
    }

    /// Asks and keeps the answer; true when nothing more follows.
    async fn ask_once(&self, place: &Place, mut input: UsageSummaryInput) -> Result<bool, String> {
        let before = self.look(place, |kept| kept.summary.clone()).flatten();
        input.if_revision = before.as_ref().and_then(|summary| summary.revision.clone());
        let server = place.0.clone();
        let answer =
            live::command(|client| client.call::<methods::ServerGetUsageSummary>(server, &input));
        let answer = told::filled(answer.await?, before.as_deref());
        let settled = told::is_settled(&answer);
        if let Some(kept) = self.kept.borrow_mut().get_mut(place) {
            kept.summary = Some(Arc::new(answer));
            kept.error = None;
        }
        self.tell();
        Ok(settled)
    }

    fn ask_limits(self: &Rc<Self>, server: &ServerKey, anew: bool) {
        let mut at = self.limits_at.borrow_mut();
        let rests = at.get(server).is_some_and(|at| at.elapsed() < LIMITS_REST);
        if self.limits.borrow().busy.contains(server) || (rests && !anew) {
            return;
        }
        at.insert(server.clone(), Instant::now());
        self.limits.borrow_mut().busy.insert(server.clone());
        let (desk, server) = (self.clone(), server.clone());
        live::keep_running(async move {
            let input = ServerRefreshProvidersInput {
                limits_only: Some(true),
                fresh: anew.then_some(true),
                omit_providers: Some(true),
                ..ServerRefreshProvidersInput::default()
            };
            let at = server.clone();
            let answer =
                live::command(|client| client.call::<methods::ServerRefreshProviders>(at, &input));
            let answer = answer.await;
            {
                let mut limits = desk.limits.borrow_mut();
                limits.busy.remove(&server);
                match answer {
                    Ok(_) => limits.errors.remove(&server),
                    Err(error) => limits.errors.insert(server, error),
                };
            }
            desk.tell();
        });
    }

    fn readings(&self, client: &Client, days: u32) -> Vec<Reading> {
        let kept = self.kept.borrow();
        let servers = client.servers().into_iter();
        servers
            .map(|server| {
                let kept = kept.get(&(server.key.clone(), days));
                Reading {
                    phase: server.connection.phase,
                    config: server.config.clone(),
                    summary: kept.and_then(|kept| kept.summary.clone()),
                    asking: kept.is_none_or(|kept| kept.asking),
                    error: kept.and_then(|kept| kept.error.clone()),
                    server: server.key.clone(),
                    label: server.label.clone(),
                }
            })
            .collect()
    }

    fn report(&self, client: &Client, model: Option<(UsageProviderKind, &str)>) -> UsageReport {
        let filter = self.filter.borrow().clone();
        if filter.limits {
            return UsageReport::default();
        }
        let window = self
            .windows
            .borrow()
            .get(&filter.days)
            .map(|(window, _)| window.clone());
        let window = window.unwrap_or_else(|| Window::now(filter.days));
        let (servers, clock) = (picked(&filter), clock(&filter));
        let hidden: Vec<_> = filter
            .hidden
            .into_iter()
            .map(UsageProviderKind::from)
            .collect();
        let shown = Shown {
            servers: servers.as_deref(),
            hidden: &hidden,
            model,
            clock,
        };
        told::report(&self.readings(client, filter.days), &window, &shown).into()
    }

    fn limits(&self, client: &Client) -> UsageLimits {
        let filter = self.filter.borrow();
        if !filter.limits {
            return UsageLimits::default();
        }
        let picked = picked(&filter);
        told::limits(&client.servers(), picked.as_deref(), &self.limits.borrow()).into()
    }
}

/// What the Usage page shows. The servers are asked while there is one.
#[class]
pub struct UsageView {
    parts: Rc<Parts>,
    _listening: Listening,
}

#[class]
impl UsageView {
    /// Shows usage for a filter, and asks the servers for what is not known yet.
    pub fn new(filter: UsageFilter) -> Self {
        let desk = desk();
        let parts = Rc::new(Parts {
            // Told by hand: most of what changes comes from answers, not from the client.
            report: LiveValue::new(|_| false, |client| self::desk().report(client, None)),
            limits: LiveValue::new(|_| false, |client| self::desk().limits(client)),
        });
        desk.views.borrow_mut().push(Rc::downgrade(&parts));
        desk.filter.replace(filter);
        let listening = live::listen(|_, changes| {
            let of_interest =
                |server: &vanish_client::ServerChanges| server.connection || server.config;
            if changes.server_list || changes.servers.values().any(of_interest) {
                self::desk().read(false);
            }
        });
        desk.read(false);
        Self {
            parts,
            _listening: listening,
        }
    }

    /// Shows something else.
    pub fn show(&self, filter: UsageFilter) {
        let desk = desk();
        desk.filter.replace(filter);
        desk.read(false);
    }

    /// Asks every picked server anew.
    pub fn refresh(&self) {
        desk().read(true);
    }

    /// What was used.
    pub fn now(&self) -> UsageReport {
        self.parts.report.now()
    }

    /// Hears every later state of it.
    pub fn on_change(&self, #[args(report)] listener: Callback<UsageReport>) -> Stop {
        self.parts.report.on_change(listener)
    }

    /// The limits of the accounts.
    pub fn limits(&self) -> UsageLimits {
        self.parts.limits.now()
    }

    /// Hears every later state of them.
    pub fn on_limits(&self, #[args(limits)] listener: Callback<UsageLimits>) -> Stop {
        self.parts.limits.on_change(listener)
    }

    /// The same report about one model alone.
    pub fn model(&self, provider: shown::UsageProvider, model: String) -> UsageReport {
        let client = live::client();
        let report = client.map(|client| desk().report(&client, Some((provider.into(), &model))));
        report.unwrap_or_default()
    }
}

/// What the owner sets about usage.
#[module]
pub struct Usage;

fn account(id: String) -> Result<ProviderInstanceId, String> {
    ProviderInstanceId::new(id).map_err(|error| error.to_string())
}

fn config(server: &ServerKey) -> Option<Arc<ServerConfig>> {
    live::client()?.server(server)?.config.clone()
}

async fn update(server: ServerKey, input: ServerUpdateSettingsInput) -> Result<(), String> {
    let saved =
        live::command(|client| client.call::<methods::ServerUpdateSettings>(server, &input));
    saved.await?;
    Ok(())
}

#[module]
impl Usage {
    /// Lets a server read an account's own files for statistics, or forbids it.
    pub async fn allow(server: String, instance: String, allowed: bool) -> Result<(), String> {
        let (server, instance) = (ServerKey::new(server), account(instance)?);
        let config = config(&server).ok_or("Not connected to this server.")?;
        let input = told::access(&config, &instance, allowed);
        update(
            server,
            input.ok_or("This server does not know the account.")?,
        )
        .await
    }

    /// Uses one of the resets the vendor has granted, through the vendor's own program. Gives
    /// what came of it, in words.
    pub async fn use_reset(server: String, instance: String) -> Result<String, String> {
        let input = ProviderConsumeResetCreditInput {
            instance_id: account(instance)?,
            credit_id: None,
        };
        let at = ServerKey::new(server);
        let answer =
            live::command(|client| client.call::<methods::ProviderConsumeResetCredit>(at, &input));
        let answer = answer.await?;
        Ok(answer.warning.unwrap_or_else(|| {
            match answer.outcome {
                ProviderConsumeResetCreditOutcome::Reset => {
                    "Reset applied. Your windows have cleared."
                }
                ProviderConsumeResetCreditOutcome::NothingToReset => "Nothing to reset right now.",
                ProviderConsumeResetCreditOutcome::NoCredit => "No reset credit left.",
                ProviderConsumeResetCreditOutcome::AlreadyRedeemed => {
                    "That credit was already redeemed."
                }
            }
            .to_owned()
        }))
    }

    /// A server's own prices.
    pub fn prices(server: String) -> Vec<UsagePrice> {
        let config = config(&ServerKey::new(server));
        let rows = config.map(|config| told::price_rows(&config));
        rows.unwrap_or_default()
            .into_iter()
            .map(UsagePrice::from)
            .collect()
    }

    /// What keeps a price table from being saved.
    pub fn price_problems(rows: Vec<UsagePrice>) -> Vec<UsagePriceProblem> {
        let rows: Vec<_> = rows.into_iter().map(told::PriceRow::from).collect();
        let problems = told::price_problems(&rows).into_iter();
        problems.map(UsagePriceProblem::from).collect()
    }

    /// Saves what differs between the table as it was opened and as it is now.
    pub async fn save_prices(
        server: String,
        before: Vec<UsagePrice>,
        after: Vec<UsagePrice>,
    ) -> Result<(), String> {
        let rows = |rows: Vec<UsagePrice>| -> Vec<_> {
            rows.into_iter().map(told::PriceRow::from).collect()
        };
        let patch = told::price_patch(&rows(before), &rows(after));
        let patch = patch.map_err(|problems| {
            let texts: Vec<_> = problems.into_iter().map(|problem| problem.text).collect();
            texts.join(" ")
        })?;
        let Some(patch) = patch else { return Ok(()) };
        let input = ServerUpdateSettingsInput {
            patch,
            provider_instance_mutation: None,
            sparse_result: None,
            settings_defaults_digest: None,
        };
        update(ServerKey::new(server), input).await
    }
}
