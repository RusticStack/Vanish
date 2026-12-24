//! Where a tab's page is, as told to everyone, from what the page reports.

use std::sync::{Arc, LazyLock, Weak};
use std::time::Duration;

use regex::Regex;
use serde_json::json;
use vanish_contracts::{
    PreviewAutomationConsoleEntry, PreviewAutomationLoadError, PreviewAutomationNetworkEntry,
    PreviewNavStatus, PreviewNavStatusIdle, PreviewNavStatusLoadFailed,
    PreviewNavStatusLoadFailedDownload, PreviewNavStatusLoading, PreviewNavStatusSuccess, lit,
};

use super::tab::{Aborted, NAVIGATION_TIMEOUT, Tab};
use crate::cdp::Nothing;
use crate::page::{History, MAIN, Observer, PageEvent, WaitUntil};
use crate::text;
use crate::time::iso_now;

/// How long a navigation that was given up may still turn out to be a download.
const DOWNLOAD_WAIT: Duration = Duration::from_secs(5);

/// Listens to the page of a tab, on the reading thread.
pub(super) struct Listener(pub(super) Weak<Tab>);

impl Observer for Listener {
    fn page(&self, event: PageEvent<'_>) {
        if let Some(tab) = self.0.upgrade() {
            tab.heard(event);
        }
    }
}

/// The name and number of an error of the browser's network.
pub(crate) fn net_error(text: &str) -> (i64, String) {
    #[allow(clippy::unwrap_used)]
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"ERR_[A-Z\d_]+").unwrap());
    let name = NAME.find(text).map_or(text, |found| found.as_str());
    let code = match name {
        "ERR_TIMED_OUT" => -7,
        "ERR_CONNECTION_CLOSED" => -100,
        "ERR_CONNECTION_RESET" => -101,
        "ERR_CONNECTION_REFUSED" => -102,
        "ERR_NAME_NOT_RESOLVED" => -105,
        "ERR_INTERNET_DISCONNECTED" => -106,
        "ERR_ADDRESS_UNREACHABLE" => -109,
        "ERR_CERT_AUTHORITY_INVALID" => -202,
        "ERR_EMPTY_RESPONSE" => -324,
        _ => -2,
    };
    (code, name.to_owned())
}

pub(crate) fn load_failed(
    error: &PreviewAutomationLoadError,
    download: Option<PreviewNavStatusLoadFailedDownload>,
) -> PreviewNavStatus {
    PreviewNavStatus::LoadFailed(PreviewNavStatusLoadFailed {
        tag: lit::LoadFailed2,
        url: error.url.clone(),
        title: String::new(),
        code: error.code,
        description: error.description.clone(),
        download,
    })
}

impl Tab {
    fn heard(self: &Arc<Self>, event: PageEvent<'_>) {
        match event {
            PageEvent::Navigated {
                frame,
                same_document,
            } => {
                self.void_refs();
                if frame == MAIN {
                    if !same_document {
                        for viewer in self.viewers() {
                            viewer.withdraw_menu();
                            viewer.forget_find();
                        }
                    }
                    if !self.state().loading {
                        self.spawn_loaded();
                    }
                }
                self.check_chooser();
            }
            PageEvent::FrameDetached => self.void_refs(),
            PageEvent::Loaded => {
                {
                    let mut state = self.state();
                    state.first_url = None;
                    state.loading = false;
                }
                self.spawn_loaded();
            }
            PageEvent::TitleChanged => {
                let state = self.state();
                if !state.closing && state.load_error.is_none() {
                    drop(state);
                    self.spawn_loaded();
                }
            }
            PageEvent::Dialog(dialog) => self.dialog_opened(dialog),
            PageEvent::DialogClosed => self.dialog_closed(),
            PageEvent::Console {
                level,
                text,
                by_page,
                place,
            } => {
                let entry = PreviewAutomationConsoleEntry {
                    level: level.to_owned(),
                    text: text::console(text, by_page),
                    timestamp: iso_now(),
                    source: None,
                };
                self.log_console(entry, place);
            }
            PageEvent::NavigationStarted {
                url,
                number,
                redirected_from,
            } => self.navigation_started(url, number, redirected_from),
            PageEvent::Response {
                url,
                method,
                status,
            } => self.log_request(PreviewAutomationNetworkEntry {
                url: text::address(url),
                method: method.to_owned(),
                status: Some(f64::from(status)),
                failed: false,
                error_text: None,
                timestamp: iso_now(),
            }),
            PageEvent::RequestFailed {
                url,
                method,
                error,
                navigation,
            } => {
                self.log_request(PreviewAutomationNetworkEntry {
                    url: text::address(url),
                    method: method.to_owned(),
                    status: None,
                    failed: true,
                    error_text: Some(error.to_owned()),
                    timestamp: iso_now(),
                });
                if let Some(number) = navigation {
                    self.navigation_failed(url, number, error);
                }
            }
            PageEvent::FileChooser(chooser) => self.chooser_opened(chooser),
            PageEvent::Popup(window) => {
                if let Some(service) = self.service.upgrade() {
                    let tab = Arc::clone(self);
                    self.runtime
                        .spawn(async move { service.adopt(&tab, window.take()).await });
                }
            }
            PageEvent::Download(download) => {
                self.runtime.spawn(Arc::clone(self).save_download(download));
            }
            PageEvent::Closed => {
                if let Some(service) = self.service.upgrade() {
                    service.end_tab(self);
                }
            }
            PageEvent::Crashed => {
                if let Some(service) = self.service.upgrade() {
                    service.replace_crashed(self);
                }
            }
            PageEvent::Other {
                session,
                method,
                params,
            } => match method {
                "Fetch.authRequired" => self.sign_in_required(session, params),
                // Documents are held only so that their servers' sign-ins are told to us.
                "Fetch.requestPaused" => {
                    #[derive(serde::Deserialize)]
                    #[serde(rename_all = "camelCase")]
                    struct Paused {
                        request_id: String,
                    }
                    if let Ok(paused) = serde_json::from_str::<Paused>(params.get()) {
                        session.post(
                            "Fetch.continueRequest",
                            json!({ "requestId": paused.request_id }),
                        );
                    }
                }
                _ => {}
            },
        }
    }

    fn navigation_started(self: &Arc<Self>, url: &str, number: u64, redirected_from: Option<u64>) {
        // The browser gives up an app's link and keeps the page, so it is no navigation.
        if text::is_app_link(url) {
            let ended = {
                let state = self.state();
                (redirected_from == Some(state.navigation)).then_some(state.generation)
            };
            if let Some(generation) = ended {
                self.settle_aborted(generation, url, None);
            }
            return;
        }
        let stopped = {
            let mut state = self.state();
            // The first request can come after the stop that was meant for it.
            let stopped =
                state.stopped == Some(state.generation) && state.first_url.as_deref() == Some(url);
            state.first_url = None;
            state.generation += 1;
            state.navigation = number;
            state.aborted = None;
            state.loading = true;
            if state.load_error.take().is_some() {
                state.failures += 1;
            }
            state.crash = None;
            state.crashed_url = None;
            let generation = state.generation;
            if stopped {
                state.stopped = Some(generation);
            }
            stopped.then_some(generation)
        };
        self.drop_sign_in();
        if let Some(generation) = stopped {
            self.settle_stopped(generation);
            return;
        }
        self.report(PreviewNavStatus::Loading(PreviewNavStatusLoading {
            tag: lit::Loading,
            url: text::address(url),
            title: String::new(),
        }));
    }

    fn navigation_failed(self: &Arc<Self>, url: &str, number: u64, error: &str) {
        if text::is_app_link(url) {
            return;
        }
        let mut state = self.state();
        // A popup's first request began before anyone listened.
        if number != state.navigation && state.generation > 0 {
            return;
        }
        let generation = state.generation;
        if error.contains("ERR_ABORTED") {
            if state.stopped == Some(generation) {
                drop(state);
                self.settle_stopped(generation);
                return;
            }
            state.aborted = Some(Aborted {
                url: url.to_owned(),
                generation,
            });
            drop(state);
            let tab = Arc::downgrade(self);
            let url = url.to_owned();
            self.runtime.spawn(async move {
                tokio::time::sleep(DOWNLOAD_WAIT).await;
                let Some(tab) = tab.upgrade() else { return };
                let waits = {
                    let mut state = tab.state();
                    let taken = state
                        .aborted
                        .take_if(|aborted| aborted.generation == generation)
                        .is_some();
                    taken && !state.closing
                };
                if waits {
                    tab.settle_aborted(generation, &url, None);
                }
            });
            return;
        }
        state.loading = false;
        let (code, description) = net_error(error);
        let failure = PreviewAutomationLoadError {
            url: text::address(url),
            code,
            description,
        };
        state.load_error = Some(failure.clone());
        state.failures += 1;
        drop(state);
        self.report(load_failed(&failure, None));
    }

    /// The generation of the navigation that turned out to be this download, if one did.
    pub(super) fn take_aborted(&self, url: &str) -> Option<u64> {
        self.state()
            .aborted
            .take_if(|aborted| aborted.url == url)
            .map(|aborted| aborted.generation)
    }

    pub(crate) fn settle_stopped(self: &Arc<Self>, generation: u64) {
        {
            let mut state = self.state();
            if state.generation != generation || !state.loading {
                return;
            }
            state.aborted = None;
            state.loading = false;
        }
        if self.page.url() == "about:blank" {
            self.report(PreviewNavStatus::Idle(PreviewNavStatusIdle {
                tag: lit::Idle,
            }));
        } else {
            self.spawn_loaded();
        }
    }

    pub(super) fn settle_aborted(
        self: &Arc<Self>,
        generation: u64,
        url: &str,
        download: Option<PreviewNavStatusLoadFailedDownload>,
    ) {
        {
            let mut state = self.state();
            if state.generation != generation {
                return;
            }
            state.loading = false;
        }
        if self.page.url() != "about:blank" {
            self.spawn_loaded();
            return;
        }
        let failure = PreviewAutomationLoadError {
            url: text::address(url),
            code: -3,
            description: "ERR_ABORTED".to_owned(),
        };
        self.report(load_failed(&failure, download));
    }

    pub(super) fn spawn_loaded(self: &Arc<Self>) {
        self.runtime.spawn(Arc::clone(self).report_loaded());
    }

    async fn report_loaded(self: Arc<Self>) {
        let url = self.page.url();
        // The browser's own error page loads after the failure was told.
        if url == "about:blank" || url.starts_with("chrome-error://") {
            return;
        }
        let before = {
            let state = self.state();
            (state.generation, state.failures)
        };
        let title = text::title(&self.page.title().await).to_owned();
        {
            let state = self.state();
            if (state.generation, state.failures) != before || state.loading {
                return;
            }
        }
        if self.page.url() != url {
            return;
        }
        self.report(PreviewNavStatus::Success(PreviewNavStatusSuccess {
            tag: lit::Success,
            url: text::address(&url),
            title: title.clone(),
        }));
        self.page.watch_title(&title).await;
    }

    /// Tells everyone where the page is, together with whether it can go back or forward. The
    /// answers of the browser keep the reports in order.
    fn report(self: &Arc<Self>, status: PreviewNavStatus) {
        let before = {
            let state = self.state();
            (state.generation, state.failures)
        };
        let tab = Arc::clone(self);
        self.page.session().send(
            "Page.getNavigationHistory",
            Nothing {},
            Box::new(move |answer| {
                let history: Option<History> = answer
                    .ok()
                    .and_then(|history| serde_json::from_str(history.get()).ok());
                let back = history.as_ref().is_some_and(History::can_go_back);
                let forward = history.as_ref().is_some_and(History::can_go_forward);
                {
                    let mut state = tab.state();
                    // What a dead page still had to say must not replace the crash.
                    if state.crash.is_some() {
                        return;
                    }
                    let stale = matches!(status, PreviewNavStatus::Success(_))
                        && (state.generation, state.failures) != before;
                    let report = (status, back, forward);
                    if stale || state.reported.as_ref() == Some(&report) {
                        return;
                    }
                    state.reported = Some(report);
                }
                tab.publish();
            }),
        );
    }

    /// Passes the last report on.
    fn publish(&self) {
        let Some(service) = self.service.upgrade() else {
            return;
        };
        let reported = self.state().reported.clone();
        if let Some((status, back, forward)) = reported {
            // The session may be closed already.
            let _ = service
                .manager
                .report(&self.thread, &self.id, status, back, forward);
        }
    }

    /// Opens the tab's first address. What an agent does next waits for it.
    pub(super) fn start_loading(self: &Arc<Self>, url: String) {
        let (done, loaded) = tokio::sync::watch::channel(None);
        {
            let mut state = self.state();
            state.loading = true;
            state.first_url = url::Url::parse(&url).ok().map(|mut url| {
                url.set_fragment(None);
                url.into()
            });
            state.first_load = Some(loaded);
        }
        let tab = Arc::clone(self);
        let work = async move {
            let result = tab
                .unless_sign_in(tab.page.goto(&url, WaitUntil::Commit, NAVIGATION_TIMEOUT))
                .await;
            done.send_replace(Some(result));
        };
        if self.control.agent_id().is_some() {
            self.control.track(work);
        } else {
            self.runtime.spawn(work);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::net_error;

    #[test]
    fn network_errors_have_names_and_numbers() {
        assert_eq!(
            net_error("net::ERR_CONNECTION_REFUSED at http://localhost:1/"),
            (-102, "ERR_CONNECTION_REFUSED".to_owned())
        );
        assert_eq!(
            net_error("net::ERR_HTTP2_PROTOCOL_ERROR"),
            (-2, "ERR_HTTP2_PROTOCOL_ERROR".to_owned())
        );
        assert_eq!(net_error("odd"), (-2, "odd".to_owned()));
    }
}
