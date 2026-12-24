//! What agents do in tabs. An agent acts only in its own tabs and those nobody owns, and never while
//! a person controls one.

mod act;
mod mask;
mod snapshot;

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::time::Instant;
use vanish_contracts::PreviewAutomationControlReason as Reason;
use vanish_contracts::{
    BrowserNavigationTarget, PreviewAppearancePreference, PreviewAutomationActionEvent,
    PreviewAutomationActionEventStatus, PreviewAutomationClickInput, PreviewAutomationColorScheme,
    PreviewAutomationDialogInput, PreviewAutomationDragInput, PreviewAutomationEvaluateInput,
    PreviewAutomationHoverInput, PreviewAutomationNavigateInput,
    PreviewAutomationNavigateInputReadiness as Readiness, PreviewAutomationOpenInput,
    PreviewAutomationOperation, PreviewAutomationPressInput, PreviewAutomationRecordingStatus,
    PreviewAutomationResizeInput, PreviewAutomationResizeResult, PreviewAutomationScrollInput,
    PreviewAutomationSelectInput, PreviewAutomationSetColorSchemeResult, PreviewAutomationStatus,
    PreviewAutomationStatusControl, PreviewAutomationStatusDownloadsItem,
    PreviewAutomationStatusFileChooser, PreviewAutomationStatusTabsItem, PreviewAutomationTabOwner,
    PreviewAutomationTypeInput, PreviewAutomationUploadInput, PreviewAutomationWaitForInput,
    PreviewRenderedViewportSize,
};
use vanish_preview_wire::address;
use vanish_preview_wire::stream::DialogAnswer;
use vanish_preview_wire::viewport;

use crate::error::OperationError;
use crate::manager::{Adjustment, Opening};
use crate::page::{PageError, WaitUntil};
use crate::recording::{Recorder, Recording};
use crate::tabs::{Dialog, NAVIGATION_TIMEOUT, Service, Tab, net_error, no_tab};
use crate::text::{self, first_line, without_data};
use crate::time::iso_now;
use act::Acting;
use snapshot::Wanted;

const STATUS_READ: Duration = Duration::from_millis(250);
/// How long a tab that must be shown waits for the first who looks.
const REVEAL_WAIT: Duration = Duration::from_secs(1);
const NOT_VISIBLE: &str = "No client has this tab on screen: the user is not looking at this thread, or its browser panel shows something else. The tab stays in this thread's browser panel. If the user should see it, tell them to open it there; opening it again will not show it.";
const NO_SESSION: &str = "The agent session is missing. Reconnect the provider.";
const PENDING: &str =
    "A browser dialog is pending. Read preview_status and use preview_dialog first.";
const DOWNLOADS: &str = "Download is starting";

/// One call of an agent.
#[derive(Debug, Clone)]
pub struct Request {
    pub thread: String,
    /// The agent's session: it owns the tabs it opens.
    pub agent: Option<String>,
    pub tab: Option<String>,
    /// The agent itself named the tab, and does not only go on in its last one.
    pub explicit: bool,
    pub timeout: Duration,
    /// How the names of the chat's attachments begin.
    pub attachments: String,
}

#[derive(Debug, Clone)]
pub enum Operation {
    Status,
    Open(PreviewAutomationOpenInput),
    Navigate(PreviewAutomationNavigateInput),
    Resize(PreviewAutomationResizeInput),
    SetColorScheme(PreviewAutomationColorScheme),
    Dialog(PreviewAutomationDialogInput),
    Snapshot {
        /// The picture itself, not only its size.
        pixels: bool,
        /// The picture at its full size too.
        full: bool,
    },
    Click(PreviewAutomationClickInput),
    Type(PreviewAutomationTypeInput),
    Hover(PreviewAutomationHoverInput),
    Select(PreviewAutomationSelectInput),
    Drag(PreviewAutomationDragInput),
    Upload(PreviewAutomationUploadInput),
    Press(PreviewAutomationPressInput),
    Scroll(PreviewAutomationScrollInput),
    Evaluate(PreviewAutomationEvaluateInput),
    WaitFor(PreviewAutomationWaitForInput),
    RecordingStart,
    RecordingStop,
    Close,
}

impl Operation {
    #[must_use]
    pub fn kind(&self) -> PreviewAutomationOperation {
        use PreviewAutomationOperation as Kind;
        match self {
            Self::Status => Kind::Status,
            Self::Open(_) => Kind::Open,
            Self::Navigate(_) => Kind::Navigate,
            Self::Resize(_) => Kind::Resize,
            Self::SetColorScheme(_) => Kind::SetColorScheme,
            Self::Dialog(_) => Kind::Dialog,
            Self::Snapshot { .. } => Kind::Snapshot,
            Self::Click(_) => Kind::Click,
            Self::Type(_) => Kind::Type,
            Self::Hover(_) => Kind::Hover,
            Self::Select(_) => Kind::Select,
            Self::Drag(_) => Kind::Drag,
            Self::Upload(_) => Kind::Upload,
            Self::Press(_) => Kind::Press,
            Self::Scroll(_) => Kind::Scroll,
            Self::Evaluate(_) => Kind::Evaluate,
            Self::WaitFor(_) => Kind::WaitFor,
            Self::RecordingStart => Kind::RecordingStart,
            Self::RecordingStop => Kind::RecordingStop,
            Self::Close => Kind::Close,
        }
    }

    /// Reading goes on while a person controls the tab, and in the tabs of other agents.
    fn reads(&self) -> bool {
        matches!(
            self,
            Self::Status | Self::Snapshot { .. } | Self::WaitFor(_)
        )
    }
}

fn value(result: impl Serialize) -> Result<Value, OperationError> {
    serde_json::to_value(result).map_err(|error| OperationError::failed(error.to_string()))
}

fn missing_session() -> OperationError {
    OperationError::interrupted(NO_SESSION, Reason::Interrupted)
}

fn pending_dialog() -> OperationError {
    OperationError::interrupted(PENDING, Reason::DialogPending)
}

fn human_control() -> OperationError {
    OperationError::interrupted("A human controls this tab.", Reason::HumanControl)
}

fn several_tabs() -> OperationError {
    OperationError::interrupted(
        "Multiple tabs belong to this agent session. Pass a tabId from preview_open or preview_status tabs.",
        Reason::TabRequired,
    )
}

fn owner(tab: &Tab) -> PreviewAutomationTabOwner {
    if tab.control.controller().is_some() {
        PreviewAutomationTabOwner::Human
    } else if tab.control.agent_id().is_some() {
        PreviewAutomationTabOwner::Agent
    } else {
        PreviewAutomationTabOwner::Unclaimed
    }
}

fn status_url(tab: &Tab) -> Option<String> {
    if let Some(error) = tab.load_error() {
        return Some(error.url);
    }
    let url = tab.page.url();
    (url != "about:blank").then(|| text::address(&url))
}

/// A failed first or next page, told to the agent without what its address may hide.
fn check_loaded(tab: &Tab) -> Result<(), OperationError> {
    let Some(failure) = tab.load_error() else {
        return Ok(());
    };
    let url = match url::Url::parse(&failure.url) {
        Ok(mut url) => {
            // Addresses without a host have none of these.
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.set_query(None);
            url.set_fragment(None);
            without_data(url.as_str()).into_owned()
        }
        Err(_) => "the requested page".to_owned(),
    };
    Err(OperationError::failed(format!(
        "Navigation to {url} failed: {}",
        failure.description
    )))
}

fn navigation_url(input: &PreviewAutomationNavigateInput) -> Result<String, OperationError> {
    match (&input.url, &input.target) {
        (Some(url), _) => Ok(address::normalize(url)?),
        (None, Some(target)) => target_url(target),
        (None, None) => Err(OperationError::failed("No address was given.")),
    }
}

/// The address a target stands for. A port is one of this computer.
pub(crate) fn target_url(target: &BrowserNavigationTarget) -> Result<String, OperationError> {
    let port = match target {
        BrowserNavigationTarget::Url(target) => return Ok(address::normalize(&target.url)?),
        BrowserNavigationTarget::EnvironmentPort(port) => port,
    };
    let protocol = port
        .protocol
        .as_ref()
        .map_or("http", |protocol| protocol.as_str());
    let path = port.path.as_deref().unwrap_or_default();
    let slash = if path.is_empty() || path.starts_with('/') {
        ""
    } else {
        "/"
    };
    Ok(format!("{protocol}://localhost:{}{slash}{path}", port.port))
}

impl Service {
    /// Runs one operation of an agent. It goes on when the caller goes away, so that nothing is
    /// left half done.
    pub(crate) async fn run(
        self: &Arc<Self>,
        request: Request,
        operation: Operation,
    ) -> Result<Value, OperationError> {
        let service = Arc::clone(self);
        let running = self.runtime.spawn(async move {
            let result = service.operate(&request, operation).await;
            service.mark_used(&request);
            result
        });
        running
            .await
            .unwrap_or_else(|_| Err(OperationError::failed("The browser action failed.")))
    }

    fn mark_used(&self, request: &Request) {
        let now = Instant::now();
        for tab in self.tabs() {
            if tab.thread == request.thread
                && (tab.control.agent_id() == request.agent.as_deref()
                    || Some(&tab.id) == request.tab.as_ref())
            {
                tab.state().used = now;
            }
        }
    }

    async fn operate(
        &self,
        request: &Request,
        operation: Operation,
    ) -> Result<Value, OperationError> {
        let deadline = Instant::now() + request.timeout;
        let agent = request.agent.as_deref();
        match &operation {
            Operation::Status => {
                let tab = match &request.tab {
                    Some(id) => self.tab(&request.thread, id),
                    None => self.latest(&request.thread, agent),
                };
                return value(self.status(tab.as_ref(), agent).await);
            }
            Operation::Open(open) => return self.open_for_agent(request, open, deadline).await,
            Operation::RecordingStop => return self.stop_recording(request).await,
            _ => {}
        }
        let tab = self.required(request, &operation).await?;
        let agent = agent.ok_or_else(missing_session)?;
        match &operation {
            // Closing must end an action that waits for a dialog, and not wait behind it.
            Operation::Close => {
                if tab.control.agent_id().is_none() {
                    return Err(OperationError::interrupted(
                        "This tab has no agent owner. Ask the user to close it in the browser panel.",
                        Reason::UnclaimedTab,
                    ));
                }
                if tab.control.controller().is_some() {
                    return Err(human_control());
                }
                self.end_tab(&tab);
                return Ok(json!({}));
            }
            // A dialog is answered at once too: a click may wait for it.
            Operation::Dialog(input) => {
                if tab.control.controller().is_some() {
                    return Err(human_control());
                }
                let sign_in = tab
                    .state()
                    .dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.sign_in.is_some());
                if sign_in && input.accept {
                    return Err(OperationError::interrupted(
                        "Enter HTTP sign-in credentials in the Browser panel.",
                        Reason::DialogPending,
                    ));
                }
                tab.answer_dialog(&DialogAnswer {
                    accept: input.accept,
                    prompt_text: input.prompt_text.clone(),
                    auth_challenge_id: input.auth_challenge_id.clone(),
                    ..DialogAnswer::default()
                })
                .await?;
                return value(self.status(Some(&tab), Some(agent)).await);
            }
            _ => {}
        }
        let _needed = tab.painting.need();
        // Behind a dialog the page does nothing.
        if tab.state().dialog.is_none() {
            tab.painting.caught_up().await;
        }
        if operation.reads() && !tab.control.agent_can_act_now(agent) {
            if tab.control.is_closed() {
                return Err(OperationError::interrupted(
                    "This browser tab is closed.",
                    Reason::Closed,
                ));
            }
            if tab.state().dialog.is_some() {
                return Err(OperationError::interrupted(
                    "A browser dialog is pending. Read preview_status.",
                    Reason::DialogPending,
                ));
            }
            return self.perform(&tab, request, operation, deadline).await;
        }
        let _turn = tab.control.agent(agent, Some(deadline)).await?;
        if tab.state().dialog.is_some() {
            return Err(pending_dialog());
        }
        let generation = tab.control.generation();
        let result = self.perform(&tab, request, operation, deadline).await;
        if generation != tab.control.generation() {
            // Somebody took the tab meanwhile and may have changed all of it.
            tab.void_refs();
        }
        result
    }

    /// The tab an operation is for.
    async fn required(
        &self,
        request: &Request,
        operation: &Operation,
    ) -> Result<Arc<Tab>, OperationError> {
        let agent = request.agent.as_deref().ok_or_else(missing_session)?;
        if !request.explicit && self.owned(&request.thread, agent) > 1 {
            return Err(several_tabs());
        }
        let tab = match &request.tab {
            Some(id) => self.find(&request.thread, id).await.ok().flatten(),
            None => self.latest(&request.thread, Some(agent)),
        };
        let tab = tab.ok_or_else(no_tab)?;
        if !operation.reads() && !tab.control.agent_may_act(agent) {
            return Err(OperationError::interrupted(
                "This tab belongs to another agent session. You can read it, but open your own tab to act.",
                Reason::AgentMismatch,
            ));
        }
        Ok(tab)
    }

    async fn open_for_agent(
        &self,
        request: &Request,
        open: &PreviewAutomationOpenInput,
        deadline: Instant,
    ) -> Result<Value, OperationError> {
        let agent = request.agent.as_deref().ok_or_else(missing_session)?;
        let url = open.url.as_deref().map(address::normalize).transpose()?;
        let reuse = open.reuse_existing_tab.unwrap_or(true);
        if reuse && !request.explicit && self.owned(&request.thread, agent) > 1 {
            return Err(OperationError::interrupted(
                "Multiple tabs are open. Pass tabId or reuseExistingTab=false.",
                Reason::TabRequired,
            ));
        }
        let found = match &request.tab {
            Some(id) if reuse => self.find(&request.thread, id).await?,
            _ => None,
        };
        if reuse && request.explicit && found.is_none() {
            return Err(OperationError::NoTab(
                "The requested server preview tab does not exist.".to_owned(),
            ));
        }
        // The tab of another session must be named: reading it gives no right to take it over.
        let existing =
            found.filter(|tab| request.explicit || tab.control.agent_id() == Some(agent));
        let (tab, is_new) = match existing {
            Some(tab) => {
                if tab.state().dialog.is_some() {
                    return Err(pending_dialog());
                }
                (tab, false)
            }
            None => {
                let profile = self.profiles.choose(open.profile_id.as_deref())?;
                let opening = Opening {
                    thread_id: request.thread.clone(),
                    url: url.clone(),
                    profile_id: profile,
                    reveal: Some(false),
                    automation_owner: Some(agent.to_owned()),
                    ..Opening::default()
                };
                (self.open_tab(opening, true).await?, true)
            }
        };
        let _needed = tab.painting.need();
        let _turn = tab.control.agent(agent, Some(deadline)).await?;
        // The first page of a new tab may ask for a sign-in already, which is told.
        let blocked = tab
            .state()
            .dialog
            .as_ref()
            .is_some_and(|dialog| !is_new || dialog.sign_in.is_none());
        if blocked {
            return Err(pending_dialog());
        }
        let timeout = request.timeout.min(NAVIGATION_TIMEOUT);
        if is_new {
            if let Err(error) = first_page(&tab, url.is_some(), timeout).await {
                // The tab of a download must stay to save the file. Another one would be hidden,
                // without anyone who knows its name.
                if !error.to_string().contains(DOWNLOADS) {
                    self.end_tab(&tab);
                }
                return Err(error);
            }
        } else if let Some(url) = &url {
            navigate(&tab, url, Readiness::Load, timeout, Instant::now()).await?;
        }
        let show = open.open.or(open.show);
        if show != Some(false) {
            let force = show == Some(true);
            self.manager.reveal(&tab.thread, &tab.id, force)?;
            if force && !tab.is_visible() {
                let mut watched = tab.watched.subscribe();
                let wait = REVEAL_WAIT.min(deadline.saturating_duration_since(Instant::now()));
                // Nobody may look at all.
                let _ = tokio::time::timeout(wait, watched.wait_for(|count| *count > 0)).await;
            }
        }
        value(self.status(Some(&tab), Some(agent)).await)
    }

    async fn stop_recording(&self, request: &Request) -> Result<Value, OperationError> {
        let agent = request.agent.as_deref().unwrap_or_default();
        if !request.explicit && self.owned(&request.thread, agent) > 1 {
            return Err(several_tabs());
        }
        let recordings: Vec<Arc<Tab>> = self
            .tabs()
            .into_iter()
            .filter(|tab| {
                tab.thread == request.thread
                    && tab.control.agent_may_act(agent)
                    && tab.state().recording.is_some()
                    && !tab.is_recorded()
            })
            .collect();
        let wanted = request.tab.clone().or_else(|| {
            self.latest(&request.thread, request.agent.as_deref())
                .map(|tab| tab.id.clone())
        });
        let only = (!request.explicit && recordings.len() == 1)
            .then(|| recordings.first())
            .flatten();
        let tab = recordings
            .iter()
            .find(|tab| Some(&tab.id) == wanted.as_ref())
            .or(only)
            .ok_or_else(|| {
                OperationError::NotRecording("No recording is active for this thread.".to_owned())
            })?;
        // Without a deadline: a stop that comes late would leave the recording running.
        let _turn = tab.control.agent(agent, None).await?;
        let (folder, owner) = (&self.attachments, &request.attachments);
        value(Recording::stop(tab, Recorder::Agent, folder, owner).await?)
    }

    async fn perform(
        &self,
        tab: &Arc<Tab>,
        request: &Request,
        operation: Operation,
        deadline: Instant,
    ) -> Result<Value, OperationError> {
        // Time spent waiting behind other work counts too.
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        let acting = Acting {
            tab,
            deadline,
            timeout,
        };
        let agent = request.agent.as_deref();
        match operation {
            Operation::Navigate(input) => {
                let url = navigation_url(&input)?;
                let readiness = input.readiness.unwrap_or(Readiness::Load);
                let timeout = input
                    .timeout_ms
                    .map_or(request.timeout, Duration::from_millis);
                // Since the request came in.
                let started = deadline - request.timeout;
                recorded(
                    tab,
                    "navigate",
                    navigate(tab, &url, readiness, timeout, started),
                )
                .await?;
                value(self.status(Some(tab), agent).await)
            }
            Operation::Resize(input) => {
                let setting = viewport::resolve(&input)
                    .ok_or_else(|| OperationError::failed("Unknown viewport preset."))?;
                self.manager.resize(&tab.thread, &tab.id, setting.clone())?;
                tab.apply_setting(setting.clone()).await?;
                let size = tab.page.viewport();
                value(PreviewAutomationResizeResult {
                    tab_id: tab.id.clone(),
                    setting,
                    viewport: Some(PreviewRenderedViewportSize {
                        width: size.width.into(),
                        height: size.height.into(),
                    }),
                })
            }
            Operation::SetColorScheme(color_scheme) => {
                let wanted = match color_scheme {
                    PreviewAutomationColorScheme::System => PreviewAppearancePreference::System,
                    PreviewAutomationColorScheme::Light => PreviewAppearancePreference::Light,
                    PreviewAutomationColorScheme::Dark => PreviewAppearancePreference::Dark,
                };
                let snapshot = self.manager.adjust(
                    &tab.thread,
                    &tab.id,
                    Adjustment {
                        color_scheme: Some(wanted),
                        ..Adjustment::default()
                    },
                )?;
                tab.apply_rendering(&snapshot).await?;
                value(PreviewAutomationSetColorSchemeResult {
                    tab_id: tab.id.clone(),
                    color_scheme,
                })
            }
            Operation::Snapshot { pixels, full } => {
                snapshot::take(self, tab, Wanted { pixels, full }).await
            }
            Operation::Click(input) => recorded(tab, "click", acting.click(&input))
                .await
                .map(|()| Value::Null),
            Operation::Hover(input) => recorded(tab, "hover", acting.hover(&input))
                .await
                .map(|()| Value::Null),
            Operation::Drag(input) => recorded(tab, "drag", acting.drag(&input))
                .await
                .map(|()| Value::Null),
            Operation::Upload(input) => recorded(tab, "upload", acting.upload(&input))
                .await
                .map(|()| Value::Null),
            Operation::Type(input) => recorded(tab, "type", acting.type_text(&input))
                .await
                .map(|()| Value::Null),
            Operation::Press(input) => recorded(tab, "press", acting.press(&input))
                .await
                .map(|()| Value::Null),
            Operation::Scroll(input) => recorded(tab, "scroll", acting.scroll(&input))
                .await
                .map(|()| Value::Null),
            Operation::Select(input) => {
                value(recorded(tab, "select", acting.select(&input)).await?)
            }
            Operation::Evaluate(input) => acting.evaluate(&input).await,
            Operation::WaitFor(input) => acting.wait_for(&input).await.map(|()| Value::Null),
            Operation::RecordingStart => {
                let recording = Recording::start(self, tab, Recorder::Agent).await?;
                value(PreviewAutomationRecordingStatus {
                    tab_id: tab.id.clone(),
                    recording: true,
                    started_at: Some(recording.started_at.clone()),
                })
            }
            // Handled before a tab is looked for.
            Operation::Status
            | Operation::Open(_)
            | Operation::Dialog(_)
            | Operation::RecordingStop
            | Operation::Close => Ok(Value::Null),
        }
    }

    pub(crate) async fn status(
        &self,
        tab: Option<&Arc<Tab>>,
        agent: Option<&str>,
    ) -> PreviewAutomationStatus {
        let (profiles, default_profile_id) = self.profiles.status();
        let mut status = PreviewAutomationStatus {
            available: true,
            visible: false,
            not_visible_reason: None,
            profile_warning: None,
            tab_id: None,
            url: None,
            title: None,
            loading: false,
            load_error: None,
            control: None,
            dialog: None,
            viewport_setting: None,
            viewport: None,
            file_chooser: None,
            downloads: None,
            tabs: None,
            profiles: Some(profiles),
            default_profile_id,
        };
        let Some(tab) = tab else { return status };
        status.url = status_url(tab);
        let answers = tab.state().dialog.is_none();
        if status.url.is_some() && answers {
            let title = tokio::time::timeout(STATUS_READ, tab.page.title()).await;
            status.title = title
                .ok()
                .filter(|title| !title.is_empty())
                .map(|title| text::title(&title).to_owned());
        }
        status.visible = tab.is_visible();
        status.not_visible_reason = (!status.visible).then(|| NOT_VISIBLE.to_owned());
        status.tab_id = Some(tab.id.clone());
        status.load_error = tab.load_error();
        status.control = Some(PreviewAutomationStatusControl {
            owner: owner(tab),
            owned_by_caller: tab.control.agent_id() == agent,
            generation: float(tab.control.generation()),
        });
        let size = tab.page.viewport();
        status.viewport = Some(PreviewRenderedViewportSize {
            width: size.width.into(),
            height: size.height.into(),
        });
        {
            let state = tab.state();
            status.loading = state.loading;
            status.dialog = Some(state.dialog.as_ref().map(Dialog::status));
            status.file_chooser =
                Some(
                    state
                        .chooser
                        .as_ref()
                        .map(|open| PreviewAutomationStatusFileChooser {
                            multiple: open.chooser.multiple,
                            accept: open.accept.clone(),
                        }),
                );
            status.viewport_setting = Some(state.setting.clone());
            status.downloads = Some(
                state
                    .downloads
                    .iter()
                    .map(|saved| PreviewAutomationStatusDownloadsItem {
                        file_name: saved.name.clone(),
                        path: saved.path.to_string_lossy().into_owned(),
                        size_bytes: float(saved.bytes),
                        url: saved.url.clone(),
                        completed_at: saved.at.clone(),
                    })
                    .collect(),
            );
        }
        status.tabs = Some(
            self.tabs()
                .iter()
                .filter(|other| other.thread == tab.thread)
                .map(|other| PreviewAutomationStatusTabsItem {
                    tab_id: other.id.clone(),
                    url: status_url(other),
                    opener_tab_id: other.opener.clone(),
                    owner: Some(owner(other)),
                    owned_by_caller: Some(other.control.agent_id() == agent),
                    visible: Some(other.is_visible()),
                    profile_id: other.profile.clone(),
                })
                .collect(),
        );
        status
    }
}

// Far below where whole numbers end.
#[allow(clippy::cast_precision_loss)]
fn float(number: u64) -> f64 {
    number as f64
}

/// Waits for the page a new tab was opened with.
async fn first_page(tab: &Tab, has_page: bool, timeout: Duration) -> Result<(), OperationError> {
    let first = tab.state().first_load.clone();
    if let Some(mut first) = first {
        let loaded = first.wait_for(Option::is_some).await;
        if let Ok(Some(Err(error))) = loaded.map(|result| result.clone()) {
            return Err(error.into());
        }
    }
    if has_page && !signs_in(tab) {
        let loaded = tab.page.wait_for_load(WaitUntil::Load, timeout);
        // A page that goes on loading is a page.
        let _ = tab.unless_sign_in(loaded).await;
    }
    check_loaded(tab)
}

fn signs_in(tab: &Tab) -> bool {
    tab.state()
        .dialog
        .as_ref()
        .is_some_and(|dialog| dialog.sign_in.is_some())
}

async fn navigate(
    tab: &Arc<Tab>,
    url: &str,
    readiness: Readiness,
    timeout: Duration,
    started: Instant,
) -> Result<(), OperationError> {
    let end = started + timeout;
    let left = || {
        end.saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1))
    };
    tab.state().first_url = None;
    tab.leave_busy_page(Some(left() / 2)).await;
    // The page would still open, although the agent hears that it did not.
    if Instant::now() >= end {
        return Err(OperationError::timeout(
            "This navigation expired before it could start.",
        ));
    }
    let going = {
        let (tab, url, left) = (Arc::clone(tab), url.to_owned(), left());
        async move {
            let going = tab.page.goto(&url, WaitUntil::Commit, left);
            tab.unless_sign_in(going).await
        }
    };
    if readiness == Readiness::None {
        tab.control.track(async move {
            // The events of the page tell how it went.
            let _ = going.await;
        });
        return Ok(());
    }
    let wait = if readiness == Readiness::DomContentLoaded {
        WaitUntil::DomContentLoaded
    } else {
        WaitUntil::Load
    };
    let gone = async {
        going.await?;
        if signs_in(tab) {
            return Ok(());
        }
        // The page is there: a part of it that hangs only delays the rest.
        match tab
            .unless_sign_in(tab.page.wait_for_load(wait, left()))
            .await
        {
            Err(error) if error.is_timeout() => Ok(()),
            loaded => loaded,
        }
    };
    gone.await
        .map_err(|error| navigation_error(url, error, timeout))?;
    check_loaded(tab)
}

fn navigation_error(url: &str, error: PageError, timeout: Duration) -> OperationError {
    let message = error.to_string();
    if message.contains(DOWNLOADS) {
        return OperationError::failed(format!(
            "{url} is a file this browser cannot show, so it was downloaded instead. preview_status lists it under downloads."
        ));
    }
    if message.contains("ERR_") {
        let (_, description) = net_error(&message);
        return OperationError::failed(format!("Navigation to {url} failed: {description}"));
    }
    match OperationError::from(error) {
        OperationError::Timeout {
            message,
            reason,
            stages,
            ..
        } => OperationError::Timeout {
            message,
            timeout_ms: u64::try_from(timeout.as_millis()).ok(),
            reason,
            stages,
        },
        error => error,
    }
}

/// Runs an action and keeps it in the list an agent and the user can read.
async fn recorded<T>(
    tab: &Tab,
    action: &str,
    work: impl Future<Output = Result<T, OperationError>>,
) -> Result<T, OperationError> {
    let id = uuid::Uuid::new_v4().to_string();
    tab.log_action(PreviewAutomationActionEvent {
        id: id.clone(),
        action: action.to_owned(),
        status: PreviewAutomationActionEventStatus::Running,
        started_at: iso_now(),
        completed_at: None,
        error: None,
    });
    let result = work.await;
    let mut state = tab.state();
    if let Some(event) = state.actions.iter_mut().find(|event| event.id == id) {
        event.completed_at = Some(iso_now());
        event.status = match &result {
            Ok(_) => PreviewAutomationActionEventStatus::Succeeded,
            Err(_) => PreviewAutomationActionEventStatus::Failed,
        };
        event.error = result
            .as_ref()
            .err()
            .map(|error| first_line(&error.to_string()).to_owned());
    }
    drop(state);
    result
}
