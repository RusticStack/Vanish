//! What the browser says about a page, on the reading thread.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::value::RawValue;
use tokio::sync::{OnceCell, watch};

use super::console::{RemoteObject, Source, Stack, Thrown};
use super::model::{Context, FrameKey, MAIN, OpenDialog, Pending, Request, Target, World};
use super::{Chooser, Inner, Page, PageError, WORLD, media, metrics};
use crate::browser::Download;
use crate::cdp::{CdpError, Events, Nothing, Session, read};
use crate::text;

/// A page can make up methods; those of HTTP are short.
const METHOD_LIMIT: usize = 64;

/// A question the page asks the user.
#[derive(Debug, Clone, Copy)]
pub struct Dialog<'a> {
    /// `alert`, `confirm`, `prompt` or `beforeunload`.
    pub kind: &'a str,
    pub message: &'a str,
    pub default_value: &'a str,
}

/// What a page reports.
pub enum PageEvent<'a> {
    /// A frame shows another address; `same_document` when a script only changed it.
    Navigated {
        frame: FrameKey,
        same_document: bool,
    },
    FrameDetached,
    /// The main frame has loaded.
    Loaded,
    Dialog(Dialog<'a>),
    DialogClosed,
    Console {
        level: &'a str,
        text: String,
        /// Logged by the page itself, not by the browser.
        by_page: bool,
        place: Option<String>,
    },
    /// The main frame asks for a document. `number` tells its answers from those of others.
    NavigationStarted {
        url: &'a str,
        number: u64,
        /// The navigation this one was redirected from.
        redirected_from: Option<u64>,
    },
    Response {
        url: &'a str,
        method: &'a str,
        status: u16,
    },
    RequestFailed {
        url: &'a str,
        method: &'a str,
        error: &'a str,
        /// Set for a navigation of the main frame.
        navigation: Option<u64>,
    },
    FileChooser(Chooser),
    /// The title that [`Page::watch_title`] was told is not the document's any more.
    TitleChanged,
    /// The page opened a window, which can be used now.
    Popup(NewWindow),
    Download(Download),
    Closed,
    Crashed,
    /// Any other event of one of the page's sessions.
    Other {
        session: &'a Session,
        method: &'a str,
        params: &'a RawValue,
    },
}

/// A window that a page opened. It closes when nobody takes it.
pub struct NewWindow {
    page: Page,
    taken: bool,
}

impl NewWindow {
    pub(crate) fn new(page: Page) -> Self {
        Self { page, taken: false }
    }

    #[must_use]
    pub fn page(&self) -> &Page {
        &self.page
    }

    #[must_use]
    pub fn take(mut self) -> Page {
        self.taken = true;
        self.page.clone()
    }
}

impl Drop for NewWindow {
    fn drop(&mut self) {
        if !self.taken {
            self.page.close(false);
        }
    }
}

/// Hears of a page on the reading thread: it must not block.
pub trait Observer: Send + Sync {
    fn page(&self, event: PageEvent<'_>);
}

/// The state of starting to listen to a page.
struct Setup {
    left: AtomicUsize,
    /// A new window's empty first document is never the one it is for.
    empty: AtomicBool,
}

struct Listener {
    page: Weak<Inner>,
    session: Session,
    target: Arc<str>,
    /// The main frame's own session, not that of a frame in another process.
    main: bool,
    /// Set for a worker, whose requests and messages count as its frame's.
    worker: Option<Option<FrameKey>>,
    setup: Arc<Setup>,
    lifecycle: Arc<AtomicBool>,
}

/// Listens to a target and starts it. Everything is sent at once; the answers come in order.
pub(super) fn attach(page: &Page, session: &Session, target: Arc<str>, main: bool) {
    let setup = Arc::new(Setup {
        left: AtomicUsize::new(1),
        empty: AtomicBool::new(false),
    });
    let lifecycle = Arc::new(AtomicBool::new(false));
    session.listen(Arc::new(Listener {
        page: page.weak(),
        session: session.clone(),
        target: Arc::clone(&target),
        main,
        worker: None,
        setup: Arc::clone(&setup),
        lifecycle: Arc::clone(&lifecycle),
    }));
    let step = |method: &'static str, params: serde_json::Value| {
        setup.left.fetch_add(1, Ordering::Relaxed);
        let (weak, setup) = (page.weak(), Arc::clone(&setup));
        session.send(
            method,
            params,
            Box::new(move |answer| {
                if let Some(page) = weak.upgrade().map(Page) {
                    settled(&page, &setup, main, answer.err());
                }
            }),
        );
    };
    step("Page.enable", json!({}));
    {
        let (weak, session, lifecycle) = (page.weak(), session.clone(), Arc::clone(&lifecycle));
        let (target, setup) = (Arc::clone(&target), Arc::clone(&setup));
        setup.left.fetch_add(1, Ordering::Relaxed);
        let listening = session.clone();
        session.send(
            "Page.getFrameTree",
            Nothing {},
            Box::new(move |answer| {
                let Some(page) = weak.upgrade().map(Page) else {
                    return;
                };
                let error = match answer.and_then(|tree| read::<Tree>("Page.getFrameTree", tree)) {
                    Ok(Tree { frame_tree }) => {
                        let blank = main && matches!(&*frame_tree.frame.url, "" | ":");
                        setup.empty.store(blank, Ordering::Relaxed);
                        lifecycle.store(!blank, Ordering::Relaxed);
                        adopt_tree(&page, &listening, &target, main, &frame_tree);
                        None
                    }
                    Err(error) => Some(error),
                };
                settled(&page, &setup, main, error);
            }),
        );
    }
    step("Log.enable", json!({}));
    {
        let (weak, setup, lifecycle) = (page.weak(), Arc::clone(&setup), Arc::clone(&lifecycle));
        setup.left.fetch_add(1, Ordering::Relaxed);
        session.send(
            "Page.setLifecycleEventsEnabled",
            json!({ "enabled": true }),
            Box::new(move |answer| {
                lifecycle.store(true, Ordering::Relaxed);
                if let Some(page) = weak.upgrade().map(Page) {
                    settled(&page, &setup, main, answer.err());
                }
            }),
        );
    }
    step("Runtime.enable", json!({}));
    if main {
        step(
            "Runtime.addBinding",
            json!({ "name": super::title::BINDING, "executionContextName": WORLD }),
        );
    }
    step(
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": "", "worldName": WORLD }),
    );
    // No body of a response is ever read, so the browser keeps none for us.
    step(
        "Network.enable",
        json!({ "maxTotalBufferSize": 0, "maxResourceBufferSize": 0 }),
    );
    step(
        "Target.setAutoAttach",
        json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }),
    );
    let options = &page.0.options;
    if main {
        step(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
        );
        step(
            "Emulation.setDeviceMetricsOverride",
            metrics(options.viewport, options.scale),
        );
    }
    if let Some(identity) = &options.identity {
        step("Emulation.setUserAgentOverride", identity.clone());
    }
    let (scheme, choosing) = {
        let model = page.model();
        (model.color_scheme.clone(), model.intercept_files)
    };
    step("Emulation.setEmulatedMedia", media(scheme.as_deref()));
    if choosing {
        step(
            "Page.setInterceptFileChooserDialog",
            json!({ "enabled": true }),
        );
    }
    for (world, source) in &options.scripts {
        step(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": source, "worldName": world, "runImmediately": true }),
        );
    }
    step("Runtime.runIfWaitingForDebugger", json!({}));
    settled(page, &setup, main, None);
}

/// One step of the start is over. The last one makes the page usable.
fn settled(page: &Page, setup: &Setup, main: bool, error: Option<CdpError>) {
    match error {
        Some(error) if error.is_closed() => {
            if main {
                page.set_ready(Err(error.into()));
            }
            return;
        }
        Some(error) => tracing::warn!(%error, "a page of the preview is not set up fully"),
        None => {}
    }
    if setup.left.fetch_sub(1, Ordering::AcqRel) == 1
        && main
        && !setup.empty.load(Ordering::Acquire)
    {
        page.set_ready(Ok(()));
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tree {
    frame_tree: FrameTree,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrameTree {
    frame: FrameInfo,
    #[serde(default)]
    child_frames: Vec<FrameTree>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrameInfo {
    id: Arc<str>,
    parent_id: Option<Arc<str>>,
    loader_id: Option<Arc<str>>,
    url: String,
    #[serde(default)]
    url_fragment: String,
}

fn adopt_tree(page: &Page, session: &Session, target: &Arc<str>, main: bool, tree: &FrameTree) {
    let mut frames = Vec::new();
    {
        let mut model = page.model();
        let mut next = vec![tree];
        while let Some(FrameTree {
            frame,
            child_frames,
        }) = next.pop()
        {
            let own_root = !main && frame.id == *target;
            if !own_root {
                let parent = frame.parent_id.as_ref().map(|id| model.frame_of(id));
                match parent {
                    Some(None) => continue,
                    Some(parent) => model.attach_frame(&frame.id, parent),
                    None => model.attach_frame(&frame.id, None),
                }
            }
            let Some(key) = model.frame_of(&frame.id) else {
                continue;
            };
            if !(own_root && matches!(&*frame.url, "" | ":")) {
                let url = format!("{}{}", frame.url, frame.url_fragment);
                model.committed(key, url, frame.loader_id.clone());
            }
            frames.push(Arc::clone(&frame.id));
            next.extend(child_frames.iter().rev());
        }
    }
    for frame in frames {
        session.post(
            "Page.createIsolatedWorld",
            json!({ "frameId": frame, "grantUniveralAccess": true, "worldName": WORLD }),
        );
    }
    page.touch();
}

/// Ends the main frame's pending navigation, for one the page itself or the user called off.
pub(super) fn abort_navigation(page: &Page, error: &str, document: Option<&Arc<str>>) {
    page.model().aborted(MAIN, error, document);
    page.touch();
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrameEvent<'a> {
    #[serde(borrow)]
    frame_id: Cow<'a, str>,
    #[serde(borrow)]
    parent_frame_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    reason: Option<Cow<'a, str>>,
    #[serde(borrow)]
    url: Option<Cow<'a, str>>,
    #[serde(borrow)]
    name: Option<Cow<'a, str>>,
    #[serde(borrow)]
    disposition: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct FrameNavigated {
    frame: FrameInfo,
}

#[derive(Deserialize)]
struct ContextCreated {
    context: ContextInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContextInfo {
    id: i64,
    #[serde(default)]
    name: String,
    aux_data: Option<AuxData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuxData {
    frame_id: Option<Arc<str>>,
    #[serde(default)]
    is_default: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContextDestroyed {
    execution_context_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BindingCalled<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
    execution_context_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConsoleCalled {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    args: Vec<RemoteObject>,
    stack_trace: Option<Stack>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExceptionThrown {
    exception_details: Thrown,
}

#[derive(Deserialize)]
struct LogAdded {
    entry: LogEntry,
}

#[derive(Deserialize)]
struct LogEntry {
    source: String,
    level: String,
    text: String,
    #[serde(default)]
    args: Vec<RemoteObject>,
    #[serde(flatten)]
    place: Source,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DialogOpening {
    #[serde(rename = "type")]
    kind: String,
    message: String,
    #[serde(default)]
    default_prompt: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChooserOpened {
    frame_id: Arc<str>,
    mode: String,
    backend_node_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Attached {
    pub(crate) session_id: String,
    pub(crate) target_info: TargetInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TargetInfo {
    pub(crate) target_id: Arc<str>,
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) parent_frame_id: Option<Arc<str>>,
    pub(crate) opener_id: Option<Arc<str>>,
    pub(crate) browser_context_id: Option<Arc<str>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Detached {
    pub(crate) session_id: Arc<str>,
    pub(crate) target_id: Option<Arc<str>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RequestSent {
    request_id: Arc<str>,
    loader_id: Option<Arc<str>>,
    frame_id: Option<Arc<str>>,
    #[serde(rename = "type")]
    kind: Option<String>,
    request: RequestInfo,
    redirect_response: Option<ResponseInfo>,
}

#[derive(Deserialize)]
struct RequestInfo {
    url: String,
    method: String,
}

#[derive(Deserialize)]
struct ResponseInfo {
    url: String,
    status: u16,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResponseReceived {
    request_id: Arc<str>,
    response: ResponseInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoadingEnded {
    request_id: Arc<str>,
    #[serde(default)]
    error_text: String,
    blocked_reason: Option<String>,
    #[serde(default)]
    canceled: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ObjectId<'a> {
    object_id: &'a str,
}

fn parsed<'a, T: Deserialize<'a>>(method: &str, params: &'a RawValue) -> Option<T> {
    match serde_json::from_str(params.get()) {
        Ok(event) => Some(event),
        Err(error) => {
            tracing::warn!(method, %error, "an event of the preview browser is unreadable");
            None
        }
    }
}

impl Events for Listener {
    fn event(&self, method: &str, params: &RawValue) {
        let Some(page) = self.page.upgrade().map(Page) else {
            return;
        };
        if self.handle(&page, method, params).is_none() {
            // Said where it was found.
        }
    }
}

impl Listener {
    fn handle(&self, page: &Page, method: &str, params: &RawValue) -> Option<()> {
        match method {
            "Page.frameAttached" => self.frame_attached(page, &parsed(method, params)?),
            "Page.frameDetached" => self.frame_detached(page, &parsed(method, params)?),
            "Page.frameNavigated" => self.frame_navigated(page, parsed(method, params)?),
            "Page.navigatedWithinDocument" => {
                let event: FrameEvent<'_> = parsed(method, params)?;
                let mut model = page.model();
                if model.is_stale(&self.target, &event.frame_id) {
                    return Some(());
                }
                let frame = model.frame_of(&event.frame_id)?;
                model.moved_within(frame, event.url.as_deref().unwrap_or_default());
                drop(model);
                page.touch();
                page.report(PageEvent::Navigated {
                    frame,
                    same_document: true,
                });
            }
            "Page.frameRequestedNavigation" => {
                let event: FrameEvent<'_> = parsed(method, params)?;
                if event.disposition.as_deref() == Some("currentTab") {
                    self.navigation_requested(page, &event.frame_id);
                }
            }
            "Page.lifecycleEvent" => self.lifecycle(page, &parsed(method, params)?),
            "Runtime.executionContextCreated" => {
                let ContextCreated { context } = parsed(method, params)?;
                self.context_created(page, context);
            }
            "Runtime.executionContextDestroyed" => {
                let event: ContextDestroyed = parsed(method, params)?;
                self.contexts_destroyed(page, Some(event.execution_context_id));
            }
            "Runtime.executionContextsCleared" => self.contexts_destroyed(page, None),
            "Runtime.consoleAPICalled" => {
                let event: ConsoleCalled = parsed(method, params)?;
                let texts: Vec<String> = event.args.iter().map(RemoteObject::text).collect();
                self.release(&event.args);
                page.report(PageEvent::Console {
                    level: &event.kind,
                    text: texts.join(" "),
                    by_page: !event.args.is_empty(),
                    place: event.stack_trace.and_then(Stack::place),
                });
            }
            "Runtime.exceptionThrown" => {
                let ExceptionThrown { exception_details } = parsed(method, params)?;
                self.release(exception_details.exception.as_slice());
                page.report(PageEvent::Console {
                    level: "error",
                    text: exception_details.text(),
                    by_page: true,
                    place: exception_details.place(),
                });
            }
            "Log.entryAdded" => {
                let LogAdded { entry } = parsed(method, params)?;
                self.release(&entry.args);
                if entry.source != "worker" {
                    page.report(PageEvent::Console {
                        level: &entry.level,
                        text: entry.text,
                        by_page: false,
                        place: entry.place.place(),
                    });
                }
            }
            "Page.javascriptDialogOpening" => {
                let event: DialogOpening = parsed(method, params)?;
                let dialog = OpenDialog {
                    kind: event.kind,
                    message: event.message,
                    default_value: event.default_prompt,
                    session: self.session.clone(),
                };
                page.model().dialog = Some(dialog.clone());
                page.touch();
                page.report(PageEvent::Dialog(dialog.shown()));
            }
            "Page.javascriptDialogClosed" => {
                page.model().dialog = None;
                page.touch();
                page.report(PageEvent::DialogClosed);
            }
            "Page.fileChooserOpened" => {
                let event: ChooserOpened = parsed(method, params)?;
                let frame = page.model().frame_of(&event.frame_id)?;
                page.report(PageEvent::FileChooser(Chooser {
                    frame,
                    node: event.backend_node_id?,
                    multiple: event.mode == "selectMultiple",
                }));
            }
            "Target.attachedToTarget" => self.target_attached(page, &parsed(method, params)?),
            "Target.detachedFromTarget" => self.target_detached(page, &parsed(method, params)?),
            "Inspector.targetCrashed" => {
                self.session.end(&CdpError::Crashed);
                if self.main {
                    ended(page, CdpError::Crashed);
                }
            }
            "Network.requestWillBeSent" => self.request_sent(page, &parsed(method, params)?),
            "Network.responseReceived" => {
                let event: ResponseReceived = parsed(method, params)?;
                let request = {
                    let mut model = page.model();
                    let request = model.requests.get_mut(&event.request_id)?;
                    request.status = Some(event.response.status);
                    request.clone()
                };
                page.report(PageEvent::Response {
                    url: &event.response.url,
                    method: &request.method,
                    status: event.response.status,
                });
            }
            "Network.loadingFinished" => {
                let event: LoadingEnded = parsed(method, params)?;
                page.model().end_request(&event.request_id);
            }
            "Network.loadingFailed" => self.request_failed(page, &parsed(method, params)?),
            "Runtime.bindingCalled" => {
                let event: BindingCalled<'_> = parsed(method, params)?;
                if event.name == super::title::BINDING {
                    page.title_changed(event.execution_context_id);
                }
            }
            "Input.dragIntercepted" => page.0.drags.intercepted(params),
            _ => page.report(PageEvent::Other {
                session: &self.session,
                method,
                params,
            }),
        }
        Some(())
    }

    fn release(&self, objects: &[RemoteObject]) {
        for object in objects {
            if let Some(object_id) = &object.object_id {
                self.session
                    .post("Runtime.releaseObject", ObjectId { object_id });
            }
        }
    }

    fn frame_attached(&self, page: &Page, event: &FrameEvent<'_>) {
        let mut model = page.model();
        let id: Arc<str> = event.frame_id.as_ref().into();
        if id != self.target
            && let Some(target) = model.targets.get_mut(&id)
        {
            // Back from another process, whose session ends soon.
            target.swapped_in = true;
            if let Some(key) = model.frame_of(&id) {
                model.remove_children(key);
            }
            return;
        }
        let parent = event
            .parent_frame_id
            .as_ref()
            .map(|parent| model.frame_of(parent));
        match parent {
            Some(None) => return,
            Some(parent) => model.attach_frame(&id, parent),
            None => model.attach_frame(&id, None),
        }
        drop(model);
        page.touch();
    }

    fn frame_detached(&self, page: &Page, event: &FrameEvent<'_>) {
        let removed = {
            let mut model = page.model();
            if model.targets.contains_key(&*event.frame_id) {
                return;
            }
            let Some(key) = model.frame_of(&event.frame_id) else {
                return;
            };
            if event.reason.as_deref() == Some("swap") {
                model.remove_children(key)
            } else {
                model.remove_frame(key);
                true
            }
        };
        page.touch();
        if removed {
            page.report(PageEvent::FrameDetached);
        }
    }

    fn frame_navigated(&self, page: &Page, event: FrameNavigated) {
        let frame = event.frame;
        let (key, children) = {
            let mut model = page.model();
            if model.is_stale(&self.target, &frame.id) {
                return;
            }
            let Some(key) = model.frame_of(&frame.id) else {
                return;
            };
            let children = model
                .frames
                .get(&key)
                .is_some_and(|frame| !frame.children.is_empty());
            let url = format!("{}{}", frame.url, frame.url_fragment);
            model.committed(key, url, frame.loader_id);
            (key, children)
        };
        page.touch();
        if self.main
            && self.setup.empty.swap(false, Ordering::AcqRel)
            && self.setup.left.load(Ordering::Acquire) == 0
        {
            page.set_ready(Ok(()));
        }
        if children {
            page.report(PageEvent::FrameDetached);
        }
        page.report(PageEvent::Navigated {
            frame: key,
            same_document: false,
        });
    }

    fn navigation_requested(&self, page: &Page, frame: &str) {
        let mut model = page.model();
        if model.is_stale(&self.target, frame) {
            return;
        }
        let Some(key) = model.frame_of(frame) else {
            return;
        };
        if key == MAIN {
            for waits in model.barriers.values_mut() {
                *waits = true;
            }
        }
        if let Some(frame) = model.frames.get_mut(&key)
            && !frame
                .pending
                .as_ref()
                .is_some_and(|pending| pending.document.is_none())
        {
            frame.pending = Some(Pending::default());
        }
        drop(model);
        page.touch();
    }

    fn lifecycle(&self, page: &Page, event: &FrameEvent<'_>) {
        if !self.lifecycle.load(Ordering::Relaxed) {
            return;
        }
        let loaded = match event.name.as_deref() {
            Some("load") => true,
            Some("DOMContentLoaded") => false,
            _ => return,
        };
        let first_load = {
            let mut model = page.model();
            if model.is_stale(&self.target, &event.frame_id) {
                return;
            }
            let Some(key) = model.frame_of(&event.frame_id) else {
                return;
            };
            let Some(frame) = model.frames.get_mut(&key) else {
                return;
            };
            if loaded {
                !std::mem::replace(&mut frame.lifecycle.loaded, true) && key == MAIN
            } else {
                frame.lifecycle.interactive = true;
                false
            }
        };
        page.touch();
        if first_load {
            page.report(PageEvent::Loaded);
        }
    }

    fn context_created(&self, page: &Page, context: ContextInfo) {
        let Some(aux) = context.aux_data else {
            return;
        };
        let Some(frame) = aux.frame_id else {
            return;
        };
        let world = if aux.is_default {
            World::Main
        } else if context.name == WORLD {
            World::Own
        } else {
            return;
        };
        let mut model = page.model();
        if model.is_stale(&self.target, &frame) {
            return;
        }
        let Some(key) = model.frame_of(&frame) else {
            return;
        };
        if let Some(target) = model.targets.get_mut(&self.target) {
            target.contexts.insert(context.id, (key, world));
        }
        if let Some(frame) = model.frames.get_mut(&key) {
            let created = Arc::new(Context {
                id: context.id,
                session: self.session.clone(),
                frame: key,
                world,
                seq: frame.seq,
                gone: watch::Sender::new(false),
                bridge: OnceCell::new(),
            });
            frame.set_context(world, Some(created));
        }
        drop(model);
        page.touch();
    }

    /// Without an id, all of the session's.
    fn contexts_destroyed(&self, page: &Page, id: Option<i64>) {
        let mut model = page.model();
        let Some(target) = model.targets.get_mut(&self.target) else {
            return;
        };
        let gone: Vec<(i64, (FrameKey, World))> = match id {
            Some(id) => target
                .contexts
                .remove(&id)
                .map(|context| (id, context))
                .into_iter()
                .collect(),
            None => target.contexts.drain().collect(),
        };
        for (id, (frame, world)) in gone {
            if let Some(frame) = model.frames.get_mut(&frame)
                && frame
                    .context(world)
                    .is_some_and(|context| context.id == id && context.session.is(&self.session))
            {
                frame.set_context(world, None);
            }
        }
        drop(model);
        page.touch();
    }

    fn target_attached(&self, page: &Page, event: &Attached) {
        let session = self.session.connection().session(&event.session_id);
        let info = &event.target_info;
        match info.kind.as_str() {
            "iframe" => {
                let known = {
                    let mut model = page.model();
                    if model.frame_of(&info.target_id).is_none() {
                        let parent = info
                            .parent_frame_id
                            .as_ref()
                            .map(|parent| model.frame_of(parent).unwrap_or(MAIN));
                        if parent.is_some() {
                            model.attach_frame(&info.target_id, parent);
                        }
                    }
                    let key = model.frame_of(&info.target_id);
                    if let Some(key) = key {
                        model.remove_children(key);
                        if let Some(frame) = model.frames.get_mut(&key) {
                            frame.set_context(World::Main, None);
                            frame.set_context(World::Own, None);
                        }
                        model.targets.insert(
                            Arc::clone(&info.target_id),
                            Target {
                                session: session.clone(),
                                swapped_in: false,
                                contexts: std::collections::HashMap::new(),
                            },
                        );
                    }
                    key.is_some()
                };
                page.touch();
                if known {
                    attach(page, &session, Arc::clone(&info.target_id), false);
                }
            }
            "worker" => {
                let frame = {
                    let mut model = page.model();
                    model.workers.insert(event.session_id.as_str().into());
                    let parent = info.parent_frame_id.as_ref().unwrap_or(&self.target);
                    model.frame_of(parent)
                };
                session.listen(Arc::new(Self {
                    page: self.page.clone(),
                    session: session.clone(),
                    target: Arc::clone(&self.target),
                    main: false,
                    worker: Some(frame),
                    setup: Arc::clone(&self.setup),
                    lifecycle: Arc::new(AtomicBool::new(false)),
                }));
                session.post("Runtime.enable", Nothing {});
                session.post(
                    "Network.enable",
                    json!({ "maxTotalBufferSize": 0, "maxResourceBufferSize": 0 }),
                );
                session.post(
                    "Target.setAutoAttach",
                    json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }),
                );
                session.post("Runtime.runIfWaitingForDebugger", Nothing {});
            }
            _ => {
                session.post("Runtime.runIfWaitingForDebugger", Nothing {});
                self.session.post(
                    "Target.detachFromTarget",
                    json!({ "sessionId": event.session_id }),
                );
            }
        }
    }

    fn target_detached(&self, page: &Page, event: &Detached) {
        let session = self.session.connection().session(&event.session_id);
        if page.model().workers.remove(&event.session_id) {
            session.end(&CdpError::Closed);
            return;
        }
        let Some(target) = event.target_id.clone().or_else(|| {
            let model = page.model();
            model
                .targets
                .iter()
                .find(|(_, target)| target.session.is(&session))
                .map(|(id, _)| Arc::clone(id))
        }) else {
            session.end(&CdpError::Closed);
            return;
        };
        let swapped_in = match page.model().targets.get(&target) {
            Some(target) if target.session.is(&session) => target.swapped_in,
            _ => {
                session.end(&CdpError::Closed);
                return;
            }
        };
        if swapped_in {
            page.model().targets.remove(&target);
            session.end(&CdpError::Closed);
            return;
        }
        // The parent may still say that the frame moved into its process.
        let weak = self.page.clone();
        self.session.send(
            "Page.enable",
            Nothing {},
            Box::new(move |_| {
                let Some(page) = weak.upgrade().map(Page) else {
                    return;
                };
                let removed = {
                    let mut model = page.model();
                    let stays = model
                        .targets
                        .get(&target)
                        .is_some_and(|target| target.swapped_in);
                    model.targets.remove(&target);
                    let key = model.frame_of(&target).filter(|_| !stays);
                    if let Some(key) = key {
                        model.remove_frame(key);
                    }
                    key.is_some()
                };
                session.end(&CdpError::Closed);
                page.touch();
                if removed {
                    page.report(PageEvent::FrameDetached);
                }
            }),
        );
    }

    fn request_sent(&self, page: &Page, event: &RequestSent) {
        if event.request.url.starts_with("data:") {
            return;
        }
        let mut model = page.model();
        let redirected = event
            .redirect_response
            .as_ref()
            .and_then(|response| Some((model.end_request(&event.request_id)?, response)));
        let frame = match (&event.frame_id, self.worker) {
            (Some(id), _) => model.frame_of(id),
            (None, Some(frame)) => frame,
            (None, None) => None,
        };
        let document = event
            .loader_id
            .as_ref()
            .filter(|loader| {
                **loader == event.request_id && event.kind.as_deref() == Some("Document")
            })
            .cloned();
        let navigates = frame == Some(MAIN) && document.is_some();
        if navigates {
            model.numbered += 1;
        }
        let url = &event.request.url;
        let request = Request {
            // A navigation is recognized by its whole address; the others are only listed.
            url: if document.is_some() {
                url.clone()
            } else {
                text::address(url)
            },
            method: text::prefix(&event.request.method, METHOD_LIMIT).to_owned(),
            number: if navigates { model.numbered } else { 0 },
            navigation: document.clone(),
            frame,
            status: None,
        };
        let number = request.number;
        if frame.is_some() {
            model.add_request(&event.request_id, request);
        }
        if let (Some(frame), Some(document)) =
            (frame.and_then(|key| model.frames.get_mut(&key)), document)
        {
            frame.pending = Some(Pending {
                document: Some(document),
                request: Some(Arc::clone(&event.request_id)),
            });
        }
        drop(model);
        page.touch();
        if let Some((request, response)) = &redirected {
            page.report(PageEvent::Response {
                url: &response.url,
                method: &request.method,
                status: response.status,
            });
        }
        if navigates {
            page.report(PageEvent::NavigationStarted {
                url: &event.request.url,
                number,
                redirected_from: redirected
                    .map(|(request, _)| request.number)
                    .filter(|number| *number > 0),
            });
        }
    }

    fn request_failed(&self, page: &Page, event: &LoadingEnded) {
        let mut model = page.model();
        let Some(request) = model.end_request(&event.request_id) else {
            return;
        };
        let error = if event.error_text.is_empty() {
            event.blocked_reason.clone().unwrap_or_default()
        } else {
            event.error_text.clone()
        };
        // An answer without content leaves the page as it is.
        if request.status == Some(204) {
            let frame = request.frame.and_then(|key| model.frames.get_mut(&key));
            if let Some(frame) = frame
                && frame
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.request.as_ref() == Some(&event.request_id))
            {
                frame.pending = None;
                if request.frame == Some(MAIN) {
                    for waits in model.barriers.values_mut() {
                        *waits = false;
                    }
                }
            }
            drop(model);
            page.touch();
            return;
        }
        if let Some(key) = request.frame
            && let Some(pending) = model
                .frames
                .get(&key)
                .and_then(|frame| frame.pending.clone())
            && pending.request.as_ref() == Some(&event.request_id)
        {
            let text = if event.canceled {
                format!("{error}; maybe frame was detached?")
            } else {
                error.clone()
            };
            model.aborted(key, &text, pending.document.as_ref());
        }
        drop(model);
        page.touch();
        page.report(PageEvent::RequestFailed {
            url: &request.url,
            method: &request.method,
            error: &error,
            navigation: (request.frame == Some(MAIN) && request.navigation.is_some())
                .then_some(request.number),
        });
    }
}

/// The page is gone; what waits for it fails.
pub(crate) fn ended(page: &Page, why: CdpError) {
    let crashed = why == CdpError::Crashed;
    let sessions = {
        let mut model = page.model();
        if model.closed == Some(CdpError::Closed) || (crashed && model.closed.is_some()) {
            return;
        }
        if !crashed {
            model.closed = Some(CdpError::Closed);
        }
        model.close(why.clone());
        model.live_sessions()
    };
    page.set_ready(Err(PageError::Closed(why.clone())));
    if !crashed {
        for session in sessions {
            session.end(&CdpError::Closed);
        }
    }
    page.touch();
    page.report(if crashed {
        PageEvent::Crashed
    } else {
        PageEvent::Closed
    });
}
