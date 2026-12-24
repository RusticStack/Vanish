//! One running browser: its contexts, pages and downloads.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::cdp::{CdpError, Events, Ignored, Session};
use crate::launch::{self, LaunchError, Process};
use crate::page::{Attached, Detached, NewWindow, Page, PageError, PageEvent, PageOptions, ended};

/// The headless shell has no badge service and kills the renderer of a service worker that calls
/// `setAppBadge`.
const BADGE_STUB: &str = r#"if (typeof WorkerNavigator === "function") for (const name of ["setAppBadge", "clearAppBadge"]) WorkerNavigator.prototype[name] = () => Promise.resolve();"#;

/// What pages may do without asking; everything else is refused. Not `loopbackNetwork`: a page that
/// comes from this computer reaches its servers without it, and no other page shall.
const PERMISSIONS: [&str; 1] = ["clipboardSanitizedWrite"];

/// Windows of one page that nobody took yet. A page can open them without end.
const NEW_WINDOWS: usize = 10;
/// A window whose first document does not come is closed.
const NEW_WINDOW_WITHIN: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub struct Browser(Arc<Inner>);

struct Inner {
    process: Process,
    root: Session,
    /// Where the browser writes downloads, each under its id.
    downloads: PathBuf,
    options: PageOptions,
    state: Mutex<State>,
    /// Counts the changes of `state`.
    changed: watch::Sender<u64>,
    runtime: tokio::runtime::Handle,
}

#[derive(Default)]
struct State {
    /// Those made here. The browser names its default one in its events too, but takes no command
    /// with that name.
    contexts: HashSet<Arc<str>>,
    pages: HashMap<Arc<str>, Page>,
    downloads: HashMap<Arc<str>, watch::Sender<Transfer>>,
}

/// How far a download is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Transfer {
    pub received: u64,
    pub total: u64,
    /// Whether all of it is there, once it has ended.
    pub ended: Option<bool>,
}

/// A file a page sends.
#[derive(Clone)]
pub struct Download {
    pub id: Arc<str>,
    pub url: String,
    pub suggested_name: String,
    /// Where it is once it has ended.
    pub path: PathBuf,
    context: Option<Arc<str>>,
    root: Session,
    transfer: watch::Receiver<Transfer>,
}

impl std::fmt::Debug for Download {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Download")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Download {
    pub fn cancel(&self) {
        cancel_download(&self.root, &self.id, self.context.as_deref());
    }

    /// Waits for the next change; nothing more comes once `ended` is set or the browser is gone.
    pub async fn changed(&mut self) -> Option<Transfer> {
        self.transfer.changed().await.ok()?;
        Some(*self.transfer.borrow_and_update())
    }

    #[must_use]
    pub fn transfer(&self) -> Transfer {
        *self.transfer.borrow()
    }
}

/// What a browser is started with.
pub struct BrowserOptions<'a> {
    pub executable: &'a Path,
    pub arguments: Vec<OsString>,
    /// Folders that end with the browser.
    pub temporary: Vec<PathBuf>,
    pub downloads: PathBuf,
    /// Made from the browser's own version.
    pub page: Box<dyn FnOnce(&launch::Version) -> PageOptions + Send + 'a>,
}

fn cancel_download(root: &Session, id: &str, context: Option<&str>) {
    root.post(
        "Browser.cancelDownload",
        with_context(json!({ "guid": id }), context),
    );
}

fn with_context(mut params: Value, context: Option<&str>) -> Value {
    if let (Some(context), Some(params)) = (context, params.as_object_mut()) {
        params.insert("browserContextId".to_owned(), context.into());
    }
    params
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadBegan {
    frame_id: Arc<str>,
    guid: Arc<str>,
    url: String,
    suggested_filename: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadProgress {
    guid: Arc<str>,
    total_bytes: f64,
    received_bytes: f64,
    state: String,
}

struct Listener(Weak<Inner>);

impl Events for Listener {
    fn event(&self, method: &str, params: &RawValue) {
        let Some(browser) = self.0.upgrade().map(Browser) else {
            return;
        };
        let handled = match method {
            "Target.attachedToTarget" => {
                serde_json::from_str(params.get()).map(|event| browser.attached(&event))
            }
            "Target.detachedFromTarget" => {
                serde_json::from_str(params.get()).map(|event| browser.detached(&event))
            }
            "Browser.downloadWillBegin" => {
                serde_json::from_str(params.get()).map(|event| browser.download_began(event))
            }
            "Browser.downloadProgress" => {
                serde_json::from_str(params.get()).map(|event| browser.download_moved(&event))
            }
            _ => Ok(()),
        };
        if let Err(error) = handled {
            tracing::warn!(method, %error, "an event of the preview browser is unreadable");
        }
    }
}

// The browser counts bytes in floating point.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn bytes(count: f64) -> u64 {
    count.max(0.0) as u64
}

impl Browser {
    /// Starts a browser. It must run in a runtime, which it uses until it ends.
    ///
    /// # Errors
    /// When the browser does not start.
    pub async fn start(options: BrowserOptions<'_>) -> Result<Self, LaunchError> {
        let process =
            launch::start(options.executable, options.arguments, options.temporary).await?;
        let page = (options.page)(&process.version);
        let root = process.connection.root();
        let browser = Self(Arc::new(Inner {
            root: root.clone(),
            downloads: options.downloads,
            options: page,
            state: Mutex::default(),
            changed: watch::Sender::new(0),
            runtime: tokio::runtime::Handle::current(),
            process,
        }));
        root.listen(Arc::new(Listener(Arc::downgrade(&browser.0))));
        let prepared = async {
            root.call::<Ignored>(
                "Target.setAutoAttach",
                json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }),
            )
            .await?;
            browser.prepare(None).await
        };
        if let Err(error) = prepared.await {
            browser.close().await;
            return Err(LaunchError {
                message: error.to_string(),
                output: String::new(),
            });
        }
        let ending = browser.clone();
        tokio::spawn(async move {
            ending.0.process.connection.closed().await;
            let pages = std::mem::take(&mut ending.state().pages);
            for page in pages.into_values() {
                ended(&page, CdpError::Closed);
            }
            ending.state().downloads.clear();
        });
        Ok(browser)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn touch(&self) {
        self.0.changed.send_modify(|count| *count += 1);
    }

    async fn prepare(&self, context: Option<&str>) -> Result<(), CdpError> {
        let downloads = self.0.root.call::<Ignored>(
            "Browser.setDownloadBehavior",
            with_context(
                json!({
                    "behavior": "allowAndName",
                    "downloadPath": self.0.downloads,
                    "eventsEnabled": true,
                }),
                context,
            ),
        );
        let permissions = self.0.root.call::<Ignored>(
            "Browser.grantPermissions",
            with_context(json!({ "permissions": PERMISSIONS }), context),
        );
        downloads.await?;
        permissions.await?;
        Ok(())
    }

    /// A context that shares nothing with the others and leaves nothing behind.
    ///
    /// # Errors
    /// When the browser is gone.
    pub async fn new_context(&self) -> Result<Arc<str>, CdpError> {
        #[derive(Deserialize)]
        struct Created {
            #[serde(rename = "browserContextId")]
            id: Arc<str>,
        }
        let created: Created = self
            .0
            .root
            .call(
                "Target.createBrowserContext",
                json!({ "disposeOnDetach": true }),
            )
            .await?;
        self.state().contexts.insert(Arc::clone(&created.id));
        self.prepare(Some(&created.id)).await?;
        Ok(created.id)
    }

    /// Ends a context with its pages.
    pub fn close_context(&self, context: &str) {
        self.state().contexts.remove(context);
        self.0.root.post(
            "Target.disposeBrowserContext",
            json!({ "browserContextId": context }),
        );
    }

    /// Opens a blank page.
    ///
    /// # Errors
    /// When the browser is gone.
    pub async fn new_page(&self, context: Option<&str>) -> Result<Page, PageError> {
        #[derive(Deserialize)]
        struct Created {
            #[serde(rename = "targetId")]
            id: Arc<str>,
        }
        let created: Created = self
            .0
            .root
            .call(
                "Target.createTarget",
                with_context(json!({ "url": "about:blank" }), context),
            )
            .await?;
        let mut changed = self.0.changed.subscribe();
        let page = loop {
            if let Some(page) = self.state().pages.get(&created.id) {
                break page.clone();
            }
            if self.is_closed() {
                return Err(PageError::closed());
            }
            tokio::select! {
                // The sender is in `self`.
                _ = changed.changed() => {}
                () = self.closed() => {}
            }
        };
        page.ready().await?;
        Ok(page)
    }

    /// The pages of a context that are still there.
    #[must_use]
    pub fn pages(&self, context: Option<&str>) -> Vec<Page> {
        self.state()
            .pages
            .values()
            .filter(|page| page.context() == context)
            .cloned()
            .collect()
    }

    fn attached(&self, event: &Attached) {
        let info = &event.target_info;
        let session = self.0.root.connection().session(&event.session_id);
        match info.kind.as_str() {
            "page" => {
                let page = {
                    let mut state = self.state();
                    if state.pages.contains_key(&info.target_id) {
                        // A second session we asked for.
                        return;
                    }
                    let context = info
                        .browser_context_id
                        .as_deref()
                        .filter(|context| state.contexts.contains(*context));
                    let page = Page::attach(
                        session,
                        self.0.root.clone(),
                        &info.target_id,
                        info.opener_id.as_deref(),
                        context,
                        self.0.options.clone(),
                    );
                    state
                        .pages
                        .insert(Arc::clone(&info.target_id), page.clone());
                    page
                };
                self.touch();
                if let Some(opener) = &info.opener_id {
                    self.window_opened(opener, NewWindow::new(page));
                }
            }
            "browser" => {}
            kind => {
                if kind == "service_worker" {
                    session.post("Runtime.evaluate", json!({ "expression": BADGE_STUB }));
                    session.post("Runtime.runIfWaitingForDebugger", json!({}));
                    return;
                }
                session.post("Runtime.runIfWaitingForDebugger", json!({}));
                self.0.root.post(
                    "Target.detachFromTarget",
                    json!({ "sessionId": event.session_id }),
                );
            }
        }
    }

    /// Tells the opener of a window once it can be used.
    fn window_opened(&self, opener: &str, window: NewWindow) {
        let opener = {
            let state = self.state();
            let new = state
                .pages
                .values()
                .filter(|page| page.opener() == Some(opener) && !page.is_observed())
                .count();
            state
                .pages
                .get(opener)
                .filter(|_| new <= NEW_WINDOWS)
                .cloned()
        };
        // Without an opener nobody would ever close it.
        let Some(opener) = opener else { return };
        self.0.runtime.spawn(async move {
            let ready = tokio::time::timeout(NEW_WINDOW_WITHIN, window.page().ready()).await;
            if let Ok(Ok(())) = ready {
                opener.report(PageEvent::Popup(window));
            }
        });
    }

    fn detached(&self, event: &Detached) {
        let gone = {
            let mut state = self.state();
            let target = state
                .pages
                .iter()
                .find(|(_, page)| page.session().id() == &*event.session_id)
                .map(|(target, _)| Arc::clone(target));
            target.and_then(|target| state.pages.remove(&target))
        };
        if let Some(page) = gone {
            ended(&page, CdpError::Closed);
            self.touch();
        }
    }

    fn download_began(&self, event: DownloadBegan) {
        let begun = {
            let mut state = self.state();
            let page = state
                .pages
                .values()
                .find(|page| page.frame_by_id(&event.frame_id).is_some());
            // A window opened only for the download never shows a page: it counts as its opener's.
            let owner = page.and_then(|page| {
                let only = page.set_ready(Err(PageError::Navigation(
                    "Starting new page download".to_owned(),
                )));
                if only {
                    state.pages.get(page.opener()?)
                } else {
                    Some(page)
                }
            });
            match owner.cloned() {
                Some(owner) => {
                    let (sender, transfer) = watch::channel(Transfer::default());
                    state.downloads.insert(Arc::clone(&event.guid), sender);
                    Ok((owner, transfer))
                }
                None => Err(state.contexts.iter().cloned().collect::<Vec<_>>()),
            }
        };
        let (owner, transfer) = match begun {
            Ok(begun) => begun,
            // Its page is gone, and which context that was in is not told.
            Err(contexts) => {
                for context in contexts
                    .iter()
                    .map(|context| Some(&**context))
                    .chain([None])
                {
                    cancel_download(&self.0.root, &event.guid, context);
                }
                return;
            }
        };
        let download = Download {
            path: self.0.downloads.join(&*event.guid),
            id: event.guid,
            url: event.url,
            suggested_name: event.suggested_filename,
            context: owner.context().map(Into::into),
            root: self.0.root.clone(),
            transfer,
        };
        owner.report(PageEvent::Download(download));
    }

    fn download_moved(&self, event: &DownloadProgress) {
        let mut state = self.state();
        let transfer = Transfer {
            received: bytes(event.received_bytes),
            total: bytes(event.total_bytes),
            ended: match event.state.as_str() {
                "completed" => Some(true),
                "canceled" => Some(false),
                _ => None,
            },
        };
        if let Some(sender) = state.downloads.get(&event.guid) {
            sender.send_replace(transfer);
        }
        if transfer.ended.is_some() {
            state.downloads.remove(&event.guid);
        }
    }

    /// The cookies that end with the browser, for one that is only put to rest.
    ///
    /// # Errors
    /// When the browser is gone.
    pub async fn session_cookies(&self) -> Result<Vec<Value>, CdpError> {
        #[derive(Deserialize)]
        struct Cookies {
            cookies: Vec<Value>,
        }
        let Cookies { mut cookies } = self.0.root.call("Storage.getCookies", json!({})).await?;
        cookies.retain(|cookie| cookie.get("session") == Some(&Value::Bool(true)));
        for cookie in &mut cookies {
            if let Some(cookie) = cookie.as_object_mut() {
                for name in ["session", "size", "expires"] {
                    cookie.remove(name);
                }
            }
        }
        Ok(cookies)
    }

    /// # Errors
    /// When the browser is gone or refuses one of them.
    pub async fn set_cookies(&self, cookies: &[Value]) -> Result<(), CdpError> {
        self.0
            .root
            .call::<Ignored>("Storage.setCookies", json!({ "cookies": cookies }))
            .await
            .map(drop)
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.0.process.connection.is_closed()
    }

    pub async fn closed(&self) {
        self.0.process.connection.closed().await;
    }

    pub async fn close(&self) {
        self.0.process.close().await;
    }

    #[must_use]
    pub fn pid(&self) -> Option<u32> {
        self.0.process.pid()
    }
}
