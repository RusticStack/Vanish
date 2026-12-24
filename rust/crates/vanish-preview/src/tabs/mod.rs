//! The open tabs, and everything that opens and closes them.

mod dialog;
mod files;
mod navigation;
mod painting;
mod tab;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use serde_json::json;
use tokio::runtime::Handle;
use tokio::time::Instant;
use vanish_contracts::PreviewAutomationControlReason as Reason;
use vanish_contracts::{PreviewAutomationLoadError, PreviewNavStatus, PreviewSessionSnapshot};
use vanish_preview_wire::stream::FromServer;
use vanish_preview_wire::viewport;

pub(crate) use dialog::Dialog;
pub(crate) use navigation::net_error;
pub(crate) use painting::{Needed, Painting};
pub(crate) use tab::{DIAGNOSTICS, NAVIGATION_TIMEOUT, Tab};

use crate::browsers::{BrowserError, Browsers, INCOGNITO, Lease};
use crate::cdp::Ignored;
use crate::error::OperationError;
use crate::manager::{Manager, Opening};
use crate::page::{Page, WaitUntil};
use crate::profiles::{self, Profiles};
use crate::shot::Shots;
use crate::text;
use crate::tools::Current;
use crate::viewer::End;

/// Tabs one agent may have open.
const AGENT_TABS: usize = 8;
/// Tabs of all agents and users.
const ALL_TABS: usize = 32;
/// Windows that pages of the user may have open in one chat. Those of an agent count as its tabs.
const WINDOWS: usize = 20;
/// An agent's tab that nobody sees and nobody uses closes after this.
const IDLE: Duration = Duration::from_secs(30 * 60);
/// How long a page may take to unload before it is closed anyway.
const CLOSING: Duration = Duration::from_secs(5);

type Work = Shared<BoxFuture<'static, Result<Arc<Tab>, BrowserError>>>;

/// A page that opened itself, and where from.
pub(crate) struct Popup {
    page: Page,
    lease: Lease,
}

/// A tab that is being opened. It counts as open.
struct Pending {
    number: u64,
    tab: Option<String>,
    agent: Option<String>,
    /// The chat of a window that a page of the user opened.
    window_in: Option<String>,
    work: Option<Work>,
}

fn window_in(thread: &str, opener: Option<&String>, agent: Option<&String>) -> Option<String> {
    (opener.is_some() && agent.is_none()).then(|| thread.to_owned())
}

#[derive(Default)]
struct Open {
    tabs: Vec<Arc<Tab>>,
    pending: Vec<Pending>,
}

impl Open {
    /// Tabs that are being opened and are not there yet.
    fn reserved(&self) -> impl Iterator<Item = &Pending> {
        self.pending.iter().filter(|pending| {
            pending
                .tab
                .as_ref()
                .is_none_or(|id| !self.tabs.iter().any(|tab| tab.id == *id))
        })
    }

    fn is_full(&self) -> bool {
        self.tabs.len() + self.reserved().count() >= ALL_TABS
    }

    fn is_full_for(&self, agent: &str) -> bool {
        let open = self
            .tabs
            .iter()
            .filter(|tab| tab.control.agent_id() == Some(agent))
            .count();
        let reserved = self
            .reserved()
            .filter(|pending| pending.agent.as_deref() == Some(agent))
            .count();
        open + reserved >= AGENT_TABS
    }

    fn is_full_of_windows(&self, thread: &str) -> bool {
        let open = self
            .tabs
            .iter()
            .filter(|tab| tab.is_window() && tab.thread == thread)
            .count();
        let reserved = self
            .reserved()
            .filter(|pending| pending.window_in.as_deref() == Some(thread))
            .count();
        open + reserved >= WINDOWS
    }

    /// The agent tabs nobody needs, the longest idle first.
    fn idle(&self) -> Vec<Arc<Tab>> {
        let now = Instant::now();
        let mut idle: Vec<(Instant, Arc<Tab>)> = self
            .tabs
            .iter()
            .filter(|tab| tab.control.agent_id().is_some() && !tab.is_visible())
            .map(|tab| (tab.state().used, Arc::clone(tab)))
            .filter(|(used, _)| now.duration_since(*used) > IDLE)
            .collect();
        idle.sort_by_key(|(used, _)| *used);
        idle.into_iter().map(|(_, tab)| tab).collect()
    }
}

/// Names for elements that no other tab and no earlier server used. Short, because an agent reads
/// one for every element of a page.
pub(crate) struct RefNames {
    namespace: String,
    next: AtomicU64,
}

impl RefNames {
    pub(crate) fn next(&self) -> String {
        let number = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        format!("vn-{}-{}", self.namespace, crate::manager::base36(number))
    }
}

pub(crate) struct Service {
    pub(crate) manager: Manager,
    pub(crate) browsers: Browsers,
    pub(crate) shots: Arc<Shots>,
    pub(crate) profiles: Profiles,
    pub(crate) refs: RefNames,
    /// Where recordings go.
    pub(crate) attachments: PathBuf,
    /// Where screenshots go.
    pub(crate) screenshots: PathBuf,
    /// The tab each agent uses.
    pub(crate) current: Current,
    /// Gives viewers, their size wishes and reservations their numbers.
    numbers: AtomicU64,
    downloads: PathBuf,
    /// How long a page nobody needs still draws.
    unwatched: Duration,
    open: Mutex<Open>,
    sweeping: AtomicBool,
    pub(crate) runtime: Handle,
    this: Weak<Self>,
}

/// Counts a tab that is being opened until it is dropped.
struct Reservation<'a> {
    service: &'a Service,
    number: u64,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.service
            .open()
            .pending
            .retain(|pending| pending.number != self.number);
    }
}

pub(crate) fn no_tab() -> OperationError {
    OperationError::NoTab(
        "No server preview tab is open for this thread. Call preview_open first.".to_owned(),
    )
}

impl Service {
    pub(crate) fn new(
        browsers: Browsers,
        folder: &std::path::Path,
        attachments: PathBuf,
        screenshots: PathBuf,
        unwatched: Option<Duration>,
        runtime: Handle,
    ) -> Arc<Self> {
        let mut namespace = uuid::Uuid::new_v4().simple().to_string();
        namespace.truncate(8);
        Arc::new_cyclic(|this| Self {
            manager: Manager::new(),
            shots: Shots::new(browsers.idle()),
            browsers,
            profiles: Profiles::read(folder.join("reported-profiles.json")),
            refs: RefNames {
                namespace,
                next: AtomicU64::new(0),
            },
            attachments,
            screenshots,
            unwatched: unwatched.unwrap_or(painting::UNWATCHED),
            current: Current::default(),
            numbers: AtomicU64::new(1),
            downloads: folder.join("downloads"),
            open: Mutex::default(),
            sweeping: AtomicBool::new(false),
            runtime,
            this: this.clone(),
        })
    }

    /// Removes the downloads of an earlier run: nobody can open them any more.
    pub(crate) async fn clean(&self) -> std::io::Result<()> {
        match tokio::fs::remove_dir_all(&self.downloads).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => self.browsers.clean().await,
        }
    }

    pub(crate) fn number(&self) -> u64 {
        self.numbers.fetch_add(1, Ordering::Relaxed)
    }

    fn open(&self) -> MutexGuard<'_, Open> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn tabs(&self) -> Vec<Arc<Tab>> {
        self.open().tabs.clone()
    }

    pub(crate) fn tab(&self, thread: &str, id: &str) -> Option<Arc<Tab>> {
        self.open()
            .tabs
            .iter()
            .find(|tab| tab.id == id && tab.thread == thread)
            .cloned()
    }

    /// The tab with its page, which starts now if it has none yet. Nothing without such a tab.
    pub(crate) async fn find(
        &self,
        thread: &str,
        id: &str,
    ) -> Result<Option<Arc<Tab>>, BrowserError> {
        if let Some(tab) = self.tab(thread, id) {
            return Ok(Some(tab));
        }
        let Ok(snapshot) = self.manager.get(thread, id) else {
            return Ok(None);
        };
        match self.ensure(&snapshot, None).await {
            Err(_) if self.manager.get(thread, id).is_err() => Ok(None),
            found => found.map(Some),
        }
    }

    /// Starts the tab's page, or waits for one that starts already.
    pub(crate) async fn ensure(
        &self,
        snapshot: &PreviewSessionSnapshot,
        popup: Option<Popup>,
    ) -> Result<Arc<Tab>, BrowserError> {
        let work = {
            let mut open = self.open();
            if let Some(tab) = open.tabs.iter().find(|tab| tab.id == snapshot.tab_id) {
                return Ok(Arc::clone(tab));
            }
            let known = open
                .pending
                .iter()
                .position(|pending| pending.tab.as_ref() == Some(&snapshot.tab_id));
            match known {
                Some(at) => {
                    let started = open
                        .pending
                        .get(at)
                        .and_then(|pending| pending.work.clone());
                    match started {
                        Some(work) => work,
                        None => {
                            let work = self.start(snapshot.clone(), popup, None);
                            if let Some(pending) = open.pending.get_mut(at) {
                                pending.work = Some(work.clone());
                            }
                            work
                        }
                    }
                }
                None => {
                    let work = self.start(snapshot.clone(), popup, None);
                    open.pending.push(Pending {
                        number: self.number(),
                        tab: Some(snapshot.tab_id.clone()),
                        agent: snapshot.automation_owner.clone(),
                        window_in: window_in(
                            &snapshot.thread_id,
                            snapshot.opener_tab_id.as_ref(),
                            snapshot.automation_owner.as_ref(),
                        ),
                        work: Some(work.clone()),
                    });
                    work
                }
            }
        };
        work.await
    }

    /// Called under the lock of `open`: the work cannot end before it is noted there.
    fn start(
        &self,
        snapshot: PreviewSessionSnapshot,
        popup: Option<Popup>,
        crashed_url: Option<String>,
    ) -> Work {
        let Some(service) = self.this.upgrade() else {
            return futures_util::future::ready(Err(BrowserError::Closed))
                .boxed()
                .shared();
        };
        let started = self.runtime.spawn(async move {
            let id = snapshot.tab_id.clone();
            let created = service.create(&snapshot, popup, crashed_url).await;
            if let Err(error) = &created {
                tracing::warn!(%error, "a tab of the preview browser did not start");
            }
            service
                .open()
                .pending
                .retain(|pending| pending.work.is_none() || pending.tab.as_ref() != Some(&id));
            created
        });
        async move { started.await.unwrap_or(Err(BrowserError::Closed)) }
            .boxed()
            .shared()
    }

    async fn create(
        &self,
        snapshot: &PreviewSessionSnapshot,
        popup: Option<Popup>,
        crashed_url: Option<String>,
    ) -> Result<Arc<Tab>, BrowserError> {
        // A tab that closed meanwhile is noticed at the end.
        let _ = self
            .manager
            .mark_headless(&snapshot.thread_id, &snapshot.tab_id);
        let adopted = popup.is_some();
        let (page, lease) = match popup {
            Some(popup) => (popup.page, popup.lease),
            None => {
                let profile = snapshot.profile_id.as_deref();
                let isolated = match profile {
                    Some(profile) => profile == INCOGNITO,
                    None => snapshot.automation_owner.is_some(),
                };
                let lease = if isolated {
                    self.browsers.isolated().await?
                } else {
                    self.browsers
                        .profile(profile.unwrap_or(profiles::DEFAULT))
                        .await?
                };
                (lease.new_page().await?, lease)
            }
        };
        let painting = Painting::new(page.clone(), self.unwatched, self.runtime.clone());
        let tab = Arc::new(Tab::new(
            snapshot,
            page,
            painting,
            lease,
            crashed_url,
            self.this.clone(),
            self.runtime.clone(),
        ));
        tab.page
            .observe(Arc::new(navigation::Listener(Arc::downgrade(&tab))));
        let ready = async {
            tab.page.intercept_files(true);
            // The browser tells of a server's sign-in only for requests that are held.
            tab.page
                .session()
                .call::<Ignored>(
                    "Fetch.enable",
                    json!({
                        "patterns": [{
                            "urlPattern": "*",
                            "resourceType": "Document",
                            "requestStage": "Request",
                        }],
                        "handleAuthRequests": true,
                    }),
                )
                .await?;
            let setting = snapshot.viewport.clone().unwrap_or_else(viewport::fill);
            tab.apply_setting(setting).await?;
            tab.apply_rendering(snapshot).await
        }
        .await;
        if let Err(error) = ready {
            tab.page.close(false);
            return Err(error.into());
        }
        self.open().tabs.push(Arc::clone(&tab));
        let closed = self
            .manager
            .get(&snapshot.thread_id, &snapshot.tab_id)
            .is_err();
        if closed || tab.page.is_closed() {
            self.end_tab(&tab);
            return Err(BrowserError::Closed);
        }
        if adopted {
            // Its page began before anyone listened.
            let loading = Arc::clone(&tab);
            self.runtime.spawn(async move {
                let loaded = loading
                    .page
                    .wait_for_load(WaitUntil::Load, NAVIGATION_TIMEOUT)
                    .await;
                if loaded.is_ok() {
                    loading.spawn_loaded();
                }
            });
        } else if let PreviewNavStatus::Loading(status) = &snapshot.nav_status {
            tab.start_loading(status.url.clone());
        }
        self.sweep();
        Ok(tab)
    }

    fn reserve(&self, opening: &Opening, reclaim: bool) -> Result<Reservation<'_>, OperationError> {
        let number = self.number();
        let agent = opening.automation_owner.as_deref();
        let window_in = window_in(
            &opening.thread_id,
            opening.opener_tab_id.as_ref(),
            opening.automation_owner.as_ref(),
        );
        loop {
            let idle = {
                let mut open = self.open();
                if let Some(thread) = &window_in
                    && open.is_full_of_windows(thread)
                {
                    return Err(OperationError::failed(format!(
                        "Pages may have {WINDOWS} windows open in one chat."
                    )));
                }
                let idle = match agent {
                    Some(agent) if open.is_full() || open.is_full_for(agent) => {
                        let idle = (reclaim && !open.is_full_for(agent))
                            .then(|| open.idle().into_iter().next())
                            .flatten();
                        Some(idle.ok_or_else(|| {
                            OperationError::interrupted(
                                format!(
                                    "Too many server browser tabs are open ({AGENT_TABS} per agent session, {ALL_TABS} per server). Close one with vanish_preview_close or reuse one from preview_status tabs."
                                ),
                                Reason::TabLimit,
                            )
                        })?)
                    }
                    _ => None,
                };
                if idle.is_none() {
                    open.pending.push(Pending {
                        number,
                        tab: None,
                        agent: agent.map(str::to_owned),
                        window_in: window_in.clone(),
                        work: None,
                    });
                }
                idle
            };
            match idle {
                Some(tab) => self.end_tab(&tab),
                None => {
                    return Ok(Reservation {
                        service: self,
                        number,
                    });
                }
            }
        }
    }

    /// Opens a tab and waits for its page, not for what it loads. `reclaim` closes an idle tab of
    /// an agent when there are too many.
    pub(crate) async fn open_tab(
        &self,
        opening: Opening,
        reclaim: bool,
    ) -> Result<Arc<Tab>, OperationError> {
        self.open_with(opening, reclaim, None).await
    }

    async fn open_with(
        &self,
        opening: Opening,
        reclaim: bool,
        popup: Option<Popup>,
    ) -> Result<Arc<Tab>, OperationError> {
        let reservation = self.reserve(&opening, reclaim)?;
        let snapshot = self.manager.open(opening, |snapshot| {
            let mut open = self.open();
            let mine = open
                .pending
                .iter_mut()
                .find(|pending| pending.number == reservation.number);
            if let Some(pending) = mine {
                pending.tab = Some(snapshot.tab_id.clone());
            }
        });
        let opened = self.ensure(&snapshot, popup).await;
        if opened.is_err() {
            self.manager.remove(&snapshot.thread_id, &snapshot.tab_id);
        }
        Ok(opened?)
    }

    /// Makes a page that opened itself a tab. It keeps its opener, so that a sign-in window can
    /// report back.
    pub(crate) async fn adopt(&self, opener: &Arc<Tab>, popup: Page) {
        let url = popup.url();
        let agent = opener.control.agent_id().map(str::to_owned);
        let controller = opener.controller();
        let scheme = {
            let state = opener.state();
            (!state.closing).then_some(state.scheme)
        };
        let Some(scheme) = scheme else {
            popup.close(false);
            return;
        };
        let web = url::Url::parse(&url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"));
        let opened = self
            .open_with(
                Opening {
                    thread_id: opener.thread.clone(),
                    url: web.then_some(url),
                    profile_id: opener.profile.clone(),
                    color_scheme: Some(scheme),
                    opener_tab_id: Some(opener.id.clone()),
                    reveal: agent.is_some().then_some(false),
                    automation_owner: agent.clone(),
                    ..Opening::default()
                },
                false,
                Some(Popup {
                    page: popup.clone(),
                    lease: opener.lease.clone(),
                }),
            )
            .await;
        match opened {
            Ok(tab) if agent.is_none() => {
                if let Some(controller) = controller {
                    controller.push(FromServer::Popup {
                        tab_id: tab.id.clone(),
                    });
                }
            }
            Ok(_) => {}
            Err(error) => {
                tracing::info!(%error, "a window a page opened was closed");
                popup.close(false);
            }
        }
    }

    fn take(&self, tab: &Arc<Tab>) -> bool {
        let mut open = self.open();
        let before = open.tabs.len();
        open.tabs.retain(|known| !known.is(tab));
        open.tabs.len() < before
    }

    /// Closes a tab, whose page may still ask nothing.
    pub(crate) fn end_tab(&self, tab: &Arc<Tab>) {
        if self.take(tab) {
            self.finish(tab, End::Gone);
            self.manager.remove(&tab.thread, &tab.id);
        }
    }

    /// Closes a tab by its name, one that has no page yet too. False without such a tab.
    pub(crate) fn close_tab(&self, thread: &str, id: &str) -> bool {
        // First out of the list: a page that starts now looks there at its end.
        let known = self.manager.remove(thread, id);
        if let Some(tab) = self.tab(thread, id)
            && self.take(&tab)
        {
            self.finish(&tab, End::Gone);
        }
        known
    }

    fn finish(&self, tab: &Arc<Tab>, end: End) {
        self.current
            .forget(|thread| !self.manager.list(thread).sessions.is_empty());
        let (viewers, recording, unload) = {
            let mut state = tab.state();
            state.closing = true;
            state.aborted = None;
            // A pending dialog keeps a page from unloading, and a dead page never answers.
            let unload = state.dialog.is_none() && state.crash.is_none();
            (
                std::mem::take(&mut state.viewers),
                state.recording.take(),
                unload,
            )
        };
        for viewer in viewers {
            viewer.end(end);
        }
        tab.watched.send_replace(0);
        tab.control.shut();
        if let Some(recording) = recording {
            recording.discard();
        }
        let tab = Arc::clone(tab);
        let downloads = self.downloads.clone();
        self.runtime.spawn(async move {
            if !tab.page.is_closed() {
                tab.page.close(unload);
                if tokio::time::timeout(CLOSING, tab.page.closed())
                    .await
                    .is_err()
                {
                    tab.page.close(false);
                }
            } else if tab.page.is_crashed() {
                tab.page.close(false);
            }
            tab.remove_downloads(&downloads).await;
        });
    }

    /// Gives a tab whose page crashed a new, blank page.
    pub(crate) fn replace_crashed(&self, tab: &Arc<Tab>) {
        let url = tab.page.url();
        let crash = PreviewAutomationLoadError {
            url: text::address(&url),
            code: -2,
            description: "Page crashed".to_owned(),
        };
        tab.state().crash = Some(crash.clone());
        // The session names the crash before a new page reads it, or it would load the address again.
        let told = self.manager.report(
            &tab.thread,
            &tab.id,
            navigation::load_failed(&crash, None),
            false,
            false,
        );
        let replaced = {
            let mut open = self.open();
            let Some(at) = open.tabs.iter().position(|known| known.is(tab)) else {
                return;
            };
            open.tabs.remove(at);
            // Whoever looks for the tab now waits for its new page.
            if told.is_ok()
                && let Ok(snapshot) = self.manager.get(&tab.thread, &tab.id)
            {
                let work = self.start(snapshot, None, Some(url));
                open.pending.push(Pending {
                    number: self.number(),
                    tab: Some(tab.id.clone()),
                    agent: tab.control.agent_id().map(str::to_owned),
                    window_in: tab.is_window().then(|| tab.thread.clone()),
                    work: Some(work),
                });
                true
            } else {
                false
            }
        };
        self.finish(tab, if replaced { End::Reconnect } else { End::Gone });
    }

    /// Closes agents' idle tabs, for as long as there are any tabs of agents.
    fn sweep(&self) {
        if self.sweeping.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = self.this.clone();
        self.runtime.spawn(async move {
            loop {
                let next = {
                    let Some(service) = this.upgrade() else {
                        return;
                    };
                    let idle = service.open().idle();
                    for tab in &idle {
                        service.end_tab(tab);
                    }
                    let oldest = service
                        .tabs()
                        .iter()
                        .filter(|tab| tab.control.agent_id().is_some())
                        .map(|tab| tab.state().used)
                        .min();
                    match oldest {
                        // One that is watched is looked at again later.
                        Some(used) => (used + IDLE).max(Instant::now() + Duration::from_secs(60)),
                        None => {
                            service.sweeping.store(false, Ordering::Release);
                            // A tab that opened just now found this still running.
                            let again = service
                                .tabs()
                                .iter()
                                .any(|tab| tab.control.agent_id().is_some());
                            if again && !service.sweeping.swap(true, Ordering::AcqRel) {
                                continue;
                            }
                            return;
                        }
                    }
                };
                tokio::time::sleep_until(next).await;
            }
        });
    }

    /// The tab an agent means when it names none: its newest, or else one the user sees, or the
    /// one used last.
    pub(crate) fn latest(&self, thread: &str, agent: Option<&str>) -> Option<Arc<Tab>> {
        let tabs: Vec<Arc<Tab>> = self
            .tabs()
            .into_iter()
            .filter(|tab| tab.thread == thread)
            .collect();
        tabs.iter()
            .filter(|tab| tab.control.agent_id() == agent)
            .max_by_key(|tab| tab.created)
            .or_else(|| {
                tabs.iter()
                    .max_by_key(|tab| (tab.is_visible(), tab.state().used))
            })
            .cloned()
    }

    /// The tabs of an agent in a chat.
    pub(crate) fn owned(&self, thread: &str, agent: &str) -> usize {
        self.open()
            .tabs
            .iter()
            .filter(|tab| tab.thread == thread && tab.control.agent_id() == Some(agent))
            .count()
    }

    /// Ends every tab and browser.
    pub(crate) async fn close(&self) {
        for tab in self.tabs() {
            if self.take(&tab) {
                self.finish(&tab, End::Reconnect);
            }
        }
        // The pictures first: what they start is known to nobody else.
        self.shots.close().await;
        self.browsers.close().await;
    }
}
