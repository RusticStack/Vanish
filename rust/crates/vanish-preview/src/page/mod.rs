//! One page: its frames, their worlds, and what happens in them.
//!
//! This is the part of Playwright's server side that its injected script does not hold, kept to
//! what the preview needs and with the same rules, so that an agent finds the behavior that the
//! tools promise.

mod actions;
mod bridge;
mod console;
mod drag;
mod error;
mod events;
mod files;
mod keyboard;
mod layout;
mod model;
mod mouse;
mod progress;
mod selectors;
mod snapshot;
mod title;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::watch;

pub use actions::{Button, Point, Rect};
pub use bridge::Element;
pub(crate) use bridge::{Argument, Handle};
pub use error::PageError;
pub(crate) use events::{Attached, Detached, ended};
pub use events::{Dialog, NewWindow, Observer, PageEvent};
pub use files::Chooser;
pub use keyboard::{Keyboard, Modifier};
pub(crate) use model::MAIN;
pub use model::{FrameKey, World};
pub use mouse::Mouse;
pub use progress::Progress;
pub use selectors::Selector;
pub(crate) use title::TITLE_LIMIT;

use crate::cdp::{CdpError, Ignored, Nothing, Session};
use model::{Lifecycle, Model, Navigation};

/// The world the injected script runs in; pages cannot see it.
pub(crate) const WORLD: &str = "vanish";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    // The scale only makes it smaller.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub(crate) fn scaled(self, scale: f64) -> Self {
        let part = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
        Self {
            width: part(self.width),
            height: part(self.height),
        }
    }
}

/// How every page of a context starts.
#[derive(Debug, Clone)]
pub struct PageOptions {
    pub viewport: Size,
    pub scale: f64,
    /// Parameters of `Emulation.setUserAgentOverride`.
    pub identity: Option<Value>,
    /// Scripts for every document, each in the named world.
    pub scripts: Vec<(&'static str, &'static str)>,
}

/// Why a navigation did not end at the page it was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitUntil {
    Commit,
    DomContentLoaded,
    Load,
}

#[derive(Clone)]
pub struct Page(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) target: Arc<str>,
    pub(crate) opener: Option<Arc<str>>,
    pub(crate) session: Session,
    pub(crate) browser: Session,
    pub(crate) context: Option<Arc<str>>,
    pub(crate) options: PageOptions,
    model: Mutex<Model>,
    /// Counts the changes of the model.
    changed: watch::Sender<u64>,
    observer: Mutex<Option<Arc<dyn Observer>>>,
    ready: watch::Sender<Option<Result<(), PageError>>>,
    barriers: AtomicU64,
    pub(crate) input: tokio::sync::Mutex<mouse::Input>,
    pub(crate) drags: drag::Interception,
}

#[derive(Deserialize)]
struct Navigated {
    #[serde(rename = "loaderId")]
    loader_id: Option<Arc<str>>,
    #[serde(rename = "errorText")]
    error_text: Option<String>,
    #[serde(rename = "isDownload", default)]
    is_download: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub current_index: usize,
    pub entries: Vec<HistoryEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
}

impl History {
    /// The blank page every tab starts at is not somewhere to go back to.
    #[must_use]
    pub fn can_go_back(&self) -> bool {
        self.current_index > 0
            && !(self.current_index == 1
                && self
                    .entries
                    .first()
                    .is_some_and(|first| first.url == "about:blank"))
    }

    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        self.current_index + 1 < self.entries.len()
    }
}

impl Page {
    /// Takes over a page the browser just made and holds for us. Called on the reading thread.
    pub(crate) fn attach(
        session: Session,
        browser: Session,
        target: &str,
        opener: Option<&str>,
        context: Option<&str>,
        options: PageOptions,
    ) -> Self {
        let target: Arc<str> = target.into();
        let page = Self(Arc::new(Inner {
            model: Mutex::new(Model::new(&target, session.clone(), options.viewport)),
            target: Arc::clone(&target),
            opener: opener.map(Into::into),
            session: session.clone(),
            browser,
            context: context.map(Into::into),
            options,
            changed: watch::Sender::new(0),
            observer: Mutex::new(None),
            ready: watch::Sender::new(None),
            barriers: AtomicU64::new(0),
            input: tokio::sync::Mutex::default(),
            drags: drag::Interception::default(),
        }));
        events::attach(&page, &session, target, true);
        page
    }

    pub(crate) fn model(&self) -> MutexGuard<'_, Model> {
        self.0.model.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn weak(&self) -> Weak<Inner> {
        Arc::downgrade(&self.0)
    }

    fn touch(&self) {
        self.0.changed.send_modify(|count| *count += 1);
    }

    /// Reports what happens from now on. Called on the reading thread: it must not block.
    pub fn observe(&self, observer: Arc<dyn Observer>) {
        *self
            .0
            .observer
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(observer);
    }

    pub(crate) fn is_observed(&self) -> bool {
        self.0
            .observer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    pub(crate) fn report(&self, event: PageEvent<'_>) {
        let observer = self
            .0
            .observer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(observer) = observer {
            observer.page(event);
        }
    }

    /// Waits until `check` finds something in the model, or the page is gone.
    pub(crate) async fn until<T>(
        &self,
        mut check: impl FnMut(&mut Model) -> Option<T>,
    ) -> Result<T, PageError> {
        let mut changed = self.0.changed.subscribe();
        loop {
            {
                let mut model = self.model();
                if let Some(found) = check(&mut model) {
                    return Ok(found);
                }
                if let Some(error) = &model.closed {
                    return Err(PageError::from(error.clone()));
                }
            }
            // The sender is in `self`.
            let _ = changed.changed().await;
        }
    }

    /// Resolves when the page can be used.
    pub(crate) async fn ready(&self) -> Result<(), PageError> {
        let mut ready = self.0.ready.subscribe();
        match ready.wait_for(Option::is_some).await {
            Ok(ready) => ready.clone().unwrap_or(Ok(())),
            Err(_) => Err(PageError::closed()),
        }
    }

    #[must_use]
    pub fn target(&self) -> &str {
        &self.0.target
    }

    #[must_use]
    pub fn opener(&self) -> Option<&str> {
        self.0.opener.as_deref()
    }

    /// The browser context the page is in; the default one has no id.
    #[must_use]
    pub fn context(&self) -> Option<&str> {
        self.0.context.as_deref()
    }

    #[must_use]
    pub fn session(&self) -> &Session {
        &self.0.session
    }

    #[must_use]
    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.model().closed.is_some()
    }

    #[must_use]
    pub fn is_crashed(&self) -> bool {
        self.model().closed == Some(CdpError::Crashed)
    }

    pub async fn closed(&self) {
        // The only end of this wait is the page's.
        let _ = self.until(|_| None::<()>).await;
    }

    #[must_use]
    pub fn url(&self) -> String {
        self.model().main().url.clone()
    }

    /// The frames, the main one first and each before those inside it.
    #[must_use]
    pub fn frames(&self) -> Vec<FrameKey> {
        self.model().tree()
    }

    #[must_use]
    pub fn frame_count(&self) -> usize {
        self.model().frames.len()
    }

    #[must_use]
    pub fn frame_url(&self, frame: FrameKey) -> Option<String> {
        self.model().frames.get(&frame).map(|data| data.url.clone())
    }

    #[must_use]
    pub fn frame_by_id(&self, id: &str) -> Option<FrameKey> {
        self.model().by_id.get(id).copied()
    }

    #[must_use]
    pub fn viewport(&self) -> Size {
        self.model().viewport
    }

    /// Tells what the open dialog asks.
    pub fn with_dialog<T>(&self, read: impl FnOnce(Dialog<'_>) -> T) -> Option<T> {
        self.model()
            .dialog
            .as_ref()
            .map(|dialog| read(dialog.shown()))
    }

    /// A session of its own on this page, for a second picture stream. It ends when dropped.
    ///
    /// # Errors
    /// When the page is gone.
    pub async fn new_session(&self) -> Result<OwnSession, CdpError> {
        #[derive(Deserialize)]
        struct Attached {
            #[serde(rename = "sessionId")]
            session_id: String,
        }
        let attached: Attached = self
            .0
            .browser
            .call(
                "Target.attachToTarget",
                json!({ "targetId": self.target(), "flatten": true }),
            )
            .await?;
        Ok(OwnSession {
            session: self.0.browser.connection().session(&attached.session_id),
            browser: self.0.browser.clone(),
        })
    }

    /// The size of the page in CSS pixels, which zoom makes smaller.
    #[must_use]
    pub fn layout(&self) -> Size {
        let model = self.model();
        zoomed(model.viewport, model.zoom)
    }

    /// # Errors
    /// When the page is gone.
    pub async fn set_viewport(&self, size: Size) -> Result<(), CdpError> {
        let zoom = self.model().zoom;
        self.set_metrics(size, zoom).await
    }

    /// # Errors
    /// When the page is gone.
    pub async fn set_zoom(&self, zoom: f64) -> Result<(), CdpError> {
        let size = self.viewport();
        self.set_metrics(size, zoom).await
    }

    async fn set_metrics(&self, size: Size, zoom: f64) -> Result<(), CdpError> {
        let previous = {
            let mut model = self.model();
            let previous = (model.viewport, model.zoom);
            (model.viewport, model.zoom) = (size, zoom);
            previous
        };
        #[allow(clippy::float_cmp)]
        if previous == (size, zoom) {
            return Ok(());
        }
        let result = self
            .0
            .session
            .call::<Ignored>(
                "Emulation.setDeviceMetricsOverride",
                metrics(zoomed(size, zoom), self.0.options.scale * zoom),
            )
            .await;
        if result.is_err() {
            let mut model = self.model();
            (model.viewport, model.zoom) = previous;
        }
        result.map(drop)
    }

    /// `None` follows the system.
    ///
    /// # Errors
    /// When the page is gone.
    pub async fn emulate_color_scheme(&self, scheme: Option<&str>) -> Result<(), CdpError> {
        let sessions = {
            let mut model = self.model();
            model.color_scheme = scheme.map(str::to_owned);
            model.live_sessions()
        };
        for session in sessions {
            session
                .call::<Ignored>("Emulation.setEmulatedMedia", media(scheme))
                .await?;
        }
        Ok(())
    }

    /// Reports file choosers instead of leaving the page without an answer.
    pub fn intercept_files(&self, enabled: bool) {
        let sessions = {
            let mut model = self.model();
            if model.intercept_files == enabled {
                return;
            }
            model.intercept_files = enabled;
            model.live_sessions()
        };
        for session in sessions {
            session.post(
                "Page.setInterceptFileChooserDialog",
                json!({ "enabled": enabled }),
            );
        }
    }

    /// # Errors
    /// When the page is gone.
    pub async fn history(&self) -> Result<History, CdpError> {
        self.0
            .session
            .call("Page.getNavigationHistory", Nothing {})
            .await
    }

    /// Opens an address in the main frame.
    ///
    /// # Errors
    /// When it fails to load, is a download, or gives way to another navigation.
    pub async fn goto(
        &self,
        url: &str,
        wait: WaitUntil,
        timeout: Duration,
    ) -> Result<(), PageError> {
        let progress = Progress::new("page.goto", timeout);
        progress.run(self.navigate(&progress, url, wait)).await
    }

    async fn navigate(
        &self,
        progress: &Progress,
        url: &str,
        wait: WaitUntil,
    ) -> Result<(), PageError> {
        progress.log(format!("navigating to \"{url}\", waiting until \"{wait}\""));
        let (since, frame) = {
            let model = self.model();
            (model.navigations, Arc::clone(&model.main().id))
        };
        let answer: Navigated = self
            .0
            .session
            .call(
                "Page.navigate",
                json!({ "url": url, "frameId": frame, "referrerPolicy": "unsafeUrl" }),
            )
            .await?;
        if answer.is_download {
            return Err(PageError::Navigation("Download is starting".to_owned()));
        }
        if let Some(error) = answer.error_text {
            return Err(PageError::Navigation(format!("{error} at {url}")));
        }
        let document = answer.loader_id;
        let navigation = self
            .until(|model| {
                model.navigations_since(since).find(|navigation| {
                    if document.is_none() {
                        return navigation.same_document;
                    }
                    !navigation.same_document
                        && (navigation.document == document || navigation.error.is_none())
                })
            })
            .await?;
        if navigation.document != document {
            return Err(PageError::Navigation(format!(
                "Navigation to \"{url}\" is interrupted by another navigation to \"{}\"",
                navigation.url
            )));
        }
        if let Some(error) = navigation.error {
            return Err(PageError::Navigation(error));
        }
        self.wait_lifecycle(wait).await
    }

    async fn wait_lifecycle(&self, wait: WaitUntil) -> Result<(), PageError> {
        self.until(|model| {
            let Lifecycle {
                interactive,
                loaded,
            } = model.main().lifecycle;
            match wait {
                WaitUntil::Commit => true,
                WaitUntil::DomContentLoaded => interactive,
                WaitUntil::Load => loaded,
            }
            .then_some(())
        })
        .await
    }

    /// # Errors
    /// When the page is gone or not loaded in time.
    pub async fn wait_for_load(&self, wait: WaitUntil, timeout: Duration) -> Result<(), PageError> {
        let progress = Progress::new("page.waitForLoadState", timeout);
        progress.run(self.wait_lifecycle(wait)).await
    }

    /// The next navigation of the main frame after the change numbered `since`.
    async fn next_navigation(
        &self,
        since: u64,
        new_document: bool,
        wait: WaitUntil,
    ) -> Result<(), PageError> {
        let navigation: Navigation = self
            .until(|model| {
                model.navigations_since(since).find(|navigation| {
                    navigation.error.is_some() || !(new_document && navigation.same_document)
                })
            })
            .await?;
        match navigation.error {
            Some(error) => Err(PageError::Navigation(error)),
            None => self.wait_lifecycle(wait).await,
        }
    }

    /// # Errors
    /// As for [`goto`](Self::goto).
    pub async fn reload(&self, wait: WaitUntil, timeout: Duration) -> Result<(), PageError> {
        let progress = Progress::new("page.reload", timeout);
        progress
            .run(async {
                let since = self.model().navigations;
                self.0
                    .session
                    .call::<Ignored>("Page.reload", Nothing {})
                    .await?;
                self.next_navigation(since, true, wait).await
            })
            .await
    }

    /// Goes `by` steps through the history; false when there is nothing there.
    ///
    /// # Errors
    /// As for [`goto`](Self::goto).
    pub async fn go(&self, by: i64, wait: WaitUntil, timeout: Duration) -> Result<bool, PageError> {
        let progress = Progress::new(
            if by < 0 {
                "page.goBack"
            } else {
                "page.goForward"
            },
            timeout,
        );
        progress
            .run(async {
                let since = self.model().navigations;
                let history = self.history().await?;
                let entry = i64::try_from(history.current_index)
                    .ok()
                    .and_then(|index| usize::try_from(index + by).ok())
                    .and_then(|index| history.entries.get(index));
                let Some(entry) = entry else { return Ok(false) };
                self.0
                    .session
                    .call::<Ignored>(
                        "Page.navigateToHistoryEntry",
                        json!({ "entryId": entry.id }),
                    )
                    .await?;
                self.next_navigation(since, false, wait).await?;
                Ok(true)
            })
            .await
    }

    /// Answers the open dialog.
    ///
    /// # Errors
    /// When none is open.
    pub async fn answer_dialog(&self, accept: bool, prompt: Option<&str>) -> Result<(), PageError> {
        let Some(dialog) = self.model().dialog.take() else {
            return Err(PageError::Other("No dialog is showing".to_owned()));
        };
        self.touch();
        if dialog.kind == "beforeunload" && !accept {
            events::abort_navigation(self, "navigation cancelled by beforeunload dialog", None);
        }
        let mut parameters = json!({ "accept": accept });
        if let (Some(prompt), Some(object)) = (prompt, parameters.as_object_mut()) {
            object.insert("promptText".to_owned(), prompt.into());
        }
        dialog
            .session
            .call::<Ignored>("Page.handleJavaScriptDialog", parameters)
            .await?;
        Ok(())
    }

    /// The title, or what is loading while the page cannot answer.
    pub async fn title(&self) -> String {
        let answer = async {
            let bridge = self.main_bridge().await?;
            bridge.value::<String>("title", vec![]).await
        };
        self.unless_stalled(model::MAIN, answer)
            .await
            .unwrap_or_else(|_| {
                let model = self.model();
                let pending = model.main().pending.as_ref();
                pending
                    .and_then(|pending| model.requests.get(pending.request.as_ref()?))
                    .map_or_else(String::new, |request| format!("Loading {}", request.url))
            })
    }

    /// Gives up when a navigation starts or a dialog opens, which hold the page's answers back.
    pub(crate) async fn unless_stalled<T>(
        &self,
        frame: FrameKey,
        answer: impl Future<Output = Result<T, PageError>>,
    ) -> Result<T, PageError> {
        let stalled = self.until(|model| {
            let busy = model
                .frames
                .get(&frame)
                .is_none_or(|frame| frame.pending.is_some());
            (model.dialog.is_some() || busy).then_some(())
        });
        tokio::select! {
            biased;
            stalled = stalled => {
                stalled?;
                Err(PageError::Other("The page is navigating or shows a dialog".to_owned()))
            }
            answer = answer => answer,
        }
    }

    /// Ends a script that keeps the page from answering for `budget`, or a second. Before a
    /// navigation starts: one within a site uses the same process and would wait for the script for
    /// ever, and the browser does not deliver the end of a script once a navigation waits.
    pub(crate) async fn stop_busy_script(&self, budget: Option<Duration>) {
        const PROBE: Duration = Duration::from_secs(1);
        let answer = self
            .0
            .session
            .call::<Ignored>("Runtime.evaluate", json!({ "expression": "0" }));
        let budget = budget.map_or(PROBE, |budget| budget.min(PROBE));
        if tokio::time::timeout(budget, answer).await.is_err() {
            // Nobody waits for it: a page that hangs without a script may never answer.
            self.0
                .session
                .post("Runtime.terminateExecution", Nothing {});
        }
    }

    /// Waits until the page drew `frames` times and its animations ended. One that the page pauses
    /// never ends, so that is waited for two seconds at most.
    pub(crate) async fn settle(&self, frames: u32) -> Result<(), PageError> {
        const SETTLE: &str = r#"async frames => {
  const paint = async count => { while (count-- > 0) await new Promise(requestAnimationFrame); };
  await paint(frames);
  const ended = Promise.allSettled(document.getAnimations()
    .filter(animation => animation.playState === "running" && animation.effect?.getComputedTiming().iterations !== Infinity)
    .map(animation => animation.finished));
  await Promise.race([ended, new Promise(resolve => setTimeout(resolve, 2000))]);
  await paint(2);
  return null;
}"#;
        let world = self.world(MAIN, World::Own).await?;
        world.call(SETTLE, vec![frames.into()]).await
    }

    /// The frame around a frame.
    pub(crate) fn parent_frame(&self, frame: FrameKey) -> Option<FrameKey> {
        self.model()
            .frames
            .get(&frame)
            .and_then(|frame| frame.parent)
    }

    /// Ends the page. With `unload` it may first ask whether to leave.
    pub fn close(&self, unload: bool) {
        if unload {
            self.0.session.post("Page.close", Nothing {});
        } else {
            self.0
                .browser
                .post("Target.closeTarget", json!({ "targetId": self.target() }));
        }
    }

    /// Runs what starts a navigation and waits for the ones it starts, as Playwright's signal
    /// barrier does.
    pub(crate) async fn with_navigations<T, E: From<PageError>>(
        &self,
        progress: &Progress,
        action: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let barrier = Barrier {
            id: self.0.barriers.fetch_add(1, Ordering::Relaxed),
            page: self,
        };
        self.model().barriers.insert(barrier.id, false);
        let result = action.await?;
        progress.log("  waiting for scheduled navigations to finish");
        // Its answer comes after the events the action caused.
        self.0
            .session
            .call::<Ignored>("Page.enable", Nothing {})
            .await
            .ok();
        self.until(|model| (model.barriers.get(&barrier.id) != Some(&true)).then_some(()))
            .await?;
        Ok(result)
    }

    /// False when it was decided before.
    pub(crate) fn set_ready(&self, result: Result<(), PageError>) -> bool {
        self.0.ready.send_if_modified(|ready| {
            let first = ready.is_none();
            if first {
                *ready = Some(result);
            }
            first
        })
    }
}

struct Barrier<'a> {
    id: u64,
    page: &'a Page,
}

impl Drop for Barrier<'_> {
    fn drop(&mut self) {
        self.page.model().barriers.remove(&self.id);
    }
}

/// See [`Page::new_session`].
pub struct OwnSession {
    session: Session,
    browser: Session,
}

impl std::ops::Deref for OwnSession {
    type Target = Session;

    fn deref(&self) -> &Session {
        &self.session
    }
}

impl Drop for OwnSession {
    fn drop(&mut self) {
        self.browser.post(
            "Target.detachFromTarget",
            json!({ "sessionId": self.session.id() }),
        );
        self.session.end(&CdpError::Closed);
    }
}

// Sizes are at most a few thousand.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn zoomed(size: Size, zoom: f64) -> Size {
    let part = |length: u32| ((f64::from(length) / zoom).round() as u32).max(1);
    Size {
        width: part(size.width),
        height: part(size.height),
    }
}

pub(crate) fn metrics(size: Size, scale: f64) -> Value {
    json!({
        "mobile": false,
        "width": size.width,
        "height": size.height,
        "screenWidth": size.width,
        "screenHeight": size.height,
        "deviceScaleFactor": scale,
        "screenOrientation": { "angle": 0, "type": "landscapePrimary" },
        "dontSetVisibleSize": false,
    })
}

fn media(scheme: Option<&str>) -> Value {
    json!({
        "media": "",
        "features": [
            { "name": "prefers-color-scheme", "value": scheme.unwrap_or_default() },
            { "name": "prefers-reduced-motion", "value": "" },
            { "name": "forced-colors", "value": "" },
            { "name": "prefers-contrast", "value": "" },
        ],
    })
}

impl std::fmt::Display for WaitUntil {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Commit => "commit",
            Self::DomContentLoaded => "domcontentloaded",
            Self::Load => "load",
        })
    }
}
