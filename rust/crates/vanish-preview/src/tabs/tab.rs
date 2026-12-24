//! One tab: its page, what the page last did, and who looks at it.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde_json::json;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::Instant;
use vanish_contracts::{
    PreviewAdjustInputClear, PreviewAppearancePreference, PreviewAutomationActionEvent,
    PreviewAutomationConsoleEntry, PreviewAutomationLoadError, PreviewAutomationNetworkEntry,
    PreviewNavStatus, PreviewSessionSnapshot, PreviewViewportSetting,
};
use vanish_preview_wire::stream::{ConsoleLine, Controller, FromServer};
use vanish_preview_wire::viewport;

use super::Service;
use super::dialog::Dialog;
use super::files::{OpenChooser, Saved};
use super::painting::Painting;
use crate::browsers::{DEFAULT_SIZE, Lease};
use crate::cdp::{CdpError, Ignored, Nothing};
use crate::control::Control;
use crate::manager::Adjustment;
use crate::page::{Page, PageError, Size};
use crate::recording::{Recorder, Recording};
use crate::viewer::Viewer;

pub(crate) const NAVIGATION_TIMEOUT: Duration = Duration::from_secs(15);
/// What an agent and a viewer read of a page's messages and requests.
pub(crate) const DIAGNOSTICS: usize = 200;
const ACTIONS: usize = 50;

/// How a tab's first page went; none while it loads.
pub(crate) type FirstLoad = watch::Receiver<Option<Result<(), PageError>>>;

pub(crate) struct Tab {
    pub(crate) thread: String,
    pub(crate) id: String,
    /// The tab whose page opened this one.
    pub(crate) opener: Option<String>,
    pub(crate) profile: Option<String>,
    pub(crate) page: Page,
    pub(crate) painting: Arc<Painting>,
    pub(crate) lease: Lease,
    pub(crate) control: Control,
    pub(crate) created: Instant,
    pub(crate) service: Weak<Service>,
    pub(crate) runtime: Handle,
    /// One picture of the page at a time, and none while an agent's snapshot is taken.
    pub(crate) capture: tokio::sync::Mutex<()>,
    /// Count the page's dialogs and sign-in prompts.
    pub(super) dialogs: watch::Sender<u64>,
    pub(super) prompts: watch::Sender<u64>,
    /// How many viewers look.
    pub(crate) watched: watch::Sender<usize>,
    state: Mutex<State>,
}

/// A line of the page's console.
pub(crate) struct Logged {
    /// Larger than that of any line before it.
    number: u64,
    pub(crate) entry: PreviewAutomationConsoleEntry,
    place: Option<String>,
}

/// The names under which an agent knows the elements of its last snapshot.
#[derive(Default)]
pub(crate) struct Refs {
    /// Grows when all of them become void.
    pub(crate) stamp: u64,
    pub(crate) names: HashMap<String, String>,
}

/// A navigation the browser gave up, mostly because it is a download.
pub(super) struct Aborted {
    pub(super) url: String,
    pub(super) generation: u64,
}

pub(crate) struct State {
    pub(crate) closing: bool,
    pub(crate) loading: bool,
    pub(crate) load_error: Option<PreviewAutomationLoadError>,
    /// Counts the changes of `load_error`.
    pub(super) failures: u64,
    /// What the dead page showed before this one took its place.
    pub(crate) crash: Option<PreviewAutomationLoadError>,
    pub(crate) crashed_url: Option<String>,
    /// Counts the documents the main frame asked for.
    pub(crate) generation: u64,
    /// The page's own number of the last of them.
    pub(super) navigation: u64,
    /// The one the user stopped.
    pub(crate) stopped: Option<u64>,
    /// The tab's first address, until it is asked for.
    pub(crate) first_url: Option<String>,
    pub(crate) first_load: Option<FirstLoad>,
    pub(super) aborted: Option<Aborted>,
    pub(super) reported: Option<(PreviewNavStatus, bool, bool)>,
    pub(crate) dialog: Option<Dialog>,
    pub(crate) chooser: Option<OpenChooser>,
    /// Counts the file pickers the page opened.
    pub(super) choosers: u64,
    pub(crate) downloads: Vec<Saved>,
    /// Downloads that go on.
    pub(super) downloading: usize,
    pub(crate) console: VecDeque<Logged>,
    pub(crate) network: VecDeque<PreviewAutomationNetworkEntry>,
    pub(crate) actions: VecDeque<PreviewAutomationActionEvent>,
    pub(crate) setting: PreviewViewportSetting,
    pub(crate) scheme: PreviewAppearancePreference,
    pub(crate) viewers: Vec<Arc<Viewer>>,
    pub(crate) recording: Option<Arc<Recording>>,
    pub(crate) refs: Refs,
    /// When an agent last used it.
    pub(crate) used: Instant,
    /// Snapshots being taken: no moving pictures meanwhile.
    pub(crate) captures: u32,
    /// Counts the snapshots.
    pub(crate) snapshots: u64,
}

pub(super) fn keep<T>(entries: &mut VecDeque<T>, entry: T, limit: usize) {
    if entries.len() >= limit {
        entries.pop_front();
    }
    entries.push_back(entry);
}

impl Tab {
    pub(super) fn new(
        snapshot: &PreviewSessionSnapshot,
        page: Page,
        painting: Arc<Painting>,
        lease: Lease,
        crashed_url: Option<String>,
        service: Weak<Service>,
        runtime: Handle,
    ) -> Self {
        let now = Instant::now();
        // The page a crash left behind is blank; the session still names what crashed.
        let crash = match &snapshot.nav_status {
            PreviewNavStatus::LoadFailed(failed) => Some(PreviewAutomationLoadError {
                url: failed.url.clone(),
                code: failed.code,
                description: failed.description.clone(),
            }),
            _ => None,
        };
        Self {
            thread: snapshot.thread_id.clone(),
            id: snapshot.tab_id.clone(),
            opener: snapshot.opener_tab_id.clone(),
            profile: snapshot.profile_id.clone(),
            page,
            painting,
            lease,
            control: Control::new(snapshot.automation_owner.clone()),
            created: now,
            service,
            runtime,
            capture: tokio::sync::Mutex::new(()),
            dialogs: watch::Sender::new(0),
            prompts: watch::Sender::new(0),
            watched: watch::Sender::new(0),
            state: Mutex::new(State {
                closing: false,
                loading: false,
                load_error: None,
                failures: 0,
                crash,
                crashed_url,
                generation: 0,
                navigation: 0,
                stopped: None,
                first_url: None,
                first_load: None,
                aborted: None,
                reported: None,
                dialog: None,
                chooser: None,
                choosers: 0,
                downloads: Vec::new(),
                downloading: 0,
                console: VecDeque::new(),
                network: VecDeque::new(),
                actions: VecDeque::new(),
                setting: snapshot.viewport.clone().unwrap_or_else(viewport::fill),
                scheme: PreviewAppearancePreference::System,
                viewers: Vec::new(),
                recording: None,
                refs: Refs::default(),
                used: now,
                captures: 0,
                snapshots: 0,
            }),
        }
    }

    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn is(self: &Arc<Self>, other: &Arc<Self>) -> bool {
        Arc::ptr_eq(self, other)
    }

    pub(crate) fn is_visible(&self) -> bool {
        *self.watched.borrow() > 0
    }

    /// Whether a page of the user opened it.
    pub(super) fn is_window(&self) -> bool {
        self.opener.is_some() && self.control.agent_id().is_none()
    }

    /// The page's last failure, for as long as nothing else was opened.
    pub(crate) fn load_error(&self) -> Option<PreviewAutomationLoadError> {
        let state = self.state();
        if state.crash.is_some() {
            return state.crash.clone();
        }
        let failed = state.load_error.clone();
        drop(state);
        failed.filter(|_| self.page.url().starts_with("chrome-error://"))
    }

    pub(super) fn log_console(&self, entry: PreviewAutomationConsoleEntry, place: Option<String>) {
        // Of the whole server: a tab that crashed goes on under its name, without its lines.
        static LINES: AtomicU64 = AtomicU64::new(1);
        let viewers = {
            let mut state = self.state();
            let number = LINES.fetch_add(1, Ordering::Relaxed);
            let line = Logged {
                number,
                entry,
                place,
            };
            keep(&mut state.console, line, DIAGNOSTICS);
            state.viewers.clone()
        };
        for viewer in viewers {
            viewer.logged();
        }
    }

    /// The lines of the console after this one, as far as they are still known.
    pub(crate) fn console_after(&self, after: u64) -> Vec<ConsoleLine> {
        let line = |logged: &Logged| ConsoleLine {
            number: logged.number,
            level: logged.entry.level.clone(),
            text: logged.entry.text.clone(),
            place: logged.place.clone(),
        };
        let state = self.state();
        let new = state.console.iter().filter(|line| line.number > after);
        new.map(line).collect()
    }

    pub(super) fn log_request(&self, entry: PreviewAutomationNetworkEntry) {
        keep(&mut self.state().network, entry, DIAGNOSTICS);
    }

    pub(crate) fn log_action(&self, entry: PreviewAutomationActionEvent) {
        keep(&mut self.state().actions, entry, ACTIONS);
    }

    /// Makes every element name of the last snapshot void.
    pub(crate) fn void_refs(&self) {
        let refs = &mut self.state().refs;
        refs.stamp += 1;
        refs.names.clear();
    }

    pub(crate) fn viewers(&self) -> Vec<Arc<Viewer>> {
        self.state().viewers.clone()
    }

    pub(crate) fn tell(&self, message: &FromServer) {
        for viewer in self.viewers() {
            viewer.push(message.clone());
        }
    }

    /// The viewer who controls the tab.
    pub(crate) fn controller(&self) -> Option<Arc<Viewer>> {
        let id = self.control.controller()?;
        self.state()
            .viewers
            .iter()
            .find(|viewer| viewer.id == id)
            .cloned()
    }

    pub(crate) fn tell_control(&self) {
        let (viewers, dialog) = {
            let state = self.state();
            (
                state.viewers.clone(),
                state.dialog.as_ref().map(Dialog::shown),
            )
        };
        let owner = self.control.controller();
        for viewer in viewers {
            viewer.push(FromServer::Control {
                can_operate: viewer.can_operate,
                controller: match owner {
                    Some(id) if id == viewer.id => Controller::You,
                    Some(_) => Controller::AnotherViewer,
                    None if self.control.agent_id().is_some() => Controller::Agent,
                    None => Controller::Unclaimed,
                },
                generation: self.control.generation(),
                dialog: dialog.clone(),
            });
        }
    }

    /// Whether a viewer records the page.
    pub(crate) fn is_recorded(&self) -> bool {
        let state = self.state();
        let recording = state.recording.as_ref();
        recording.is_some_and(|recording| recording.by == Recorder::User)
    }

    pub(crate) fn tell_recording(&self) {
        let on = self.is_recorded();
        self.tell(&FromServer::Recording { on });
    }

    pub(crate) fn tell_viewport(&self) {
        let Size { width, height } = self.page.layout();
        self.tell(&FromServer::Viewport { width, height });
    }

    /// Gives the page the size of the setting, or the one the latest viewer has room for.
    pub(crate) async fn apply_setting(
        &self,
        setting: PreviewViewportSetting,
    ) -> Result<(), CdpError> {
        let fixed = viewport::size(&setting).map(|(width, height)| Size {
            width: u32::try_from(width).unwrap_or(u32::MAX),
            height: u32::try_from(height).unwrap_or(u32::MAX),
        });
        let latest = {
            let mut state = self.state();
            state.setting = setting;
            state
                .viewers
                .iter()
                .filter_map(|viewer| viewer.wanted_size())
                .max_by_key(|(order, _)| *order)
                .map(|(_, size)| size)
        };
        self.page
            .set_viewport(fixed.or(latest).unwrap_or(DEFAULT_SIZE))
            .await?;
        self.tell_viewport();
        Ok(())
    }

    pub(crate) async fn apply_rendering(
        &self,
        snapshot: &PreviewSessionSnapshot,
    ) -> Result<(), CdpError> {
        let scheme = snapshot
            .color_scheme
            .unwrap_or(PreviewAppearancePreference::System);
        let before = std::mem::replace(&mut self.state().scheme, scheme);
        if before != scheme {
            let emulated = (scheme != PreviewAppearancePreference::System).then(|| scheme.as_str());
            self.page.emulate_color_scheme(emulated).await?;
        }
        let before = self.page.layout();
        self.page
            .set_zoom(snapshot.zoom_factor.unwrap_or(1.0))
            .await?;
        if before != self.page.layout() {
            self.tell_viewport();
        }
        Ok(())
    }

    /// Applies what a client changed in the tab's settings, and does what it asked for once.
    pub(crate) async fn adjust(
        &self,
        snapshot: &PreviewSessionSnapshot,
        asked: Adjustment,
    ) -> Result<(), CdpError> {
        self.apply_rendering(snapshot).await?;
        let session = self.page.session();
        let forget = asked.clear.map(|clear| match clear {
            PreviewAdjustInputClear::Cookies => "Network.clearBrowserCookies",
            PreviewAdjustInputClear::Cache => "Network.clearBrowserCache",
        });
        if let Some(forget) = forget {
            session.call::<Ignored>(forget, Nothing {}).await?;
        }
        if asked.hard_reload {
            self.state().first_url = None;
            self.leave_busy_page(None).await;
            session
                .call::<Ignored>("Page.reload", json!({ "ignoreCache": true }))
                .await?;
        }
        Ok(())
    }

    /// A sign-in prompt holds its navigation: whoever waits for the page goes on when it shows.
    pub(crate) async fn unless_sign_in<E>(
        &self,
        work: impl Future<Output = Result<(), E>>,
    ) -> Result<(), E> {
        let mut prompts = self.prompts.subscribe();
        tokio::select! {
            result = work => result,
            // The sender is in `self`.
            _ = prompts.changed() => Ok(()),
        }
    }

    /// Resolves with the next dialog.
    pub(crate) fn next_dialog(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut dialogs = self.dialogs.subscribe();
        async move {
            if dialogs.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }
}
