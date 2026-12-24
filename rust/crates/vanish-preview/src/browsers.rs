//! Which browser processes run: one shared by everything that leaves no trace, and one for each
//! profile, whose folder Chromium keeps for itself. A process starts with its first tab and ends
//! some minutes after its last.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use serde_json::Value;
use tokio::runtime::Handle;
use vanish_preview_wire::address::encode_component;

use crate::browser::{Browser, BrowserOptions};
use crate::cdp::CdpError;
use crate::host::{self, HostProblem};
use crate::identity;
use crate::install::{Install, InstallError, VERSION};
use crate::launch::{self, LaunchError, Process};
use crate::page::{Page, PageError, PageOptions, Size};

/// Pages are drawn at twice their size: a screencast ignores an emulated scale, so only a real one
/// keeps the pictures sharp.
pub(crate) const RENDER_SCALE: f64 = 2.0;
pub(crate) const DEFAULT_SIZE: Size = Size {
    width: 1280,
    height: 800,
};
pub const INCOGNITO: &str = "incognito";
const IDLE: Duration = Duration::from_secs(5 * 60);
/// A browser that is put to rest and does not answer is ended without its session cookies.
const COOKIES_WITHIN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BrowserError {
    #[error(transparent)]
    Install(#[from] InstallError),
    #[error(transparent)]
    Host(#[from] HostProblem),
    #[error("The server preview browser could not start. {0}")]
    Launch(String),
    #[error("The preview browser is closed.")]
    Closed,
}

impl From<CdpError> for BrowserError {
    fn from(error: CdpError) -> Self {
        Self::Launch(error.to_string())
    }
}

impl From<PageError> for BrowserError {
    fn from(error: PageError) -> Self {
        Self::Launch(error.to_string())
    }
}

/// Puts a program in front of the browser, such as one that moves it out of the server's group of
/// processes, so that the system ends the browser first when memory runs out.
pub type Launcher = Arc<
    dyn Fn(PathBuf, Vec<OsString>) -> Pin<Box<dyn Future<Output = (PathBuf, Vec<OsString>)> + Send>>
        + Send
        + Sync,
>;

pub struct BrowsersOptions {
    /// `{state}/server-browser`.
    pub folder: PathBuf,
    pub install: Install,
    /// The command that sets a Linux computer up.
    pub setup_command: String,
    pub launcher: Option<Launcher>,
    /// Scripts for every document, each in the named world.
    pub scripts: Vec<(&'static str, &'static str)>,
    /// How long a browser without tabs stays; none means the usual time.
    pub idle: Option<Duration>,
}

/// One browser process, now or later.
#[derive(Default)]
struct Slot {
    /// Held while the process starts and while it ends: a folder has one process at a time.
    browser: tokio::sync::Mutex<Option<Browser>>,
    leases: AtomicUsize,
    /// Counts the leases there ever were, so that an old timer ends nothing.
    uses: AtomicU64,
    /// What a profile's browser would forget when it is only put to rest. Kept in memory only.
    cookies: Mutex<Vec<Value>>,
}

struct Inner {
    options: BrowsersOptions,
    shared: Arc<Slot>,
    profiles: Mutex<HashMap<String, Arc<Slot>>>,
    closed: AtomicBool,
    /// Where browsers run. What ends the use of one may be dropped on another thread.
    runtime: OnceLock<Handle>,
}

#[derive(Clone)]
pub struct Browsers(Arc<Inner>);

/// What a start needs. The folder `run` ends with the browser.
struct Prepared {
    executable: PathBuf,
    arguments: Vec<OsString>,
    run: PathBuf,
    downloads: PathBuf,
}

/// The right to a browser and one of its contexts. While one is held the browser stays.
#[derive(Clone)]
pub struct Lease(Arc<Held>);

struct Held {
    browser: Browser,
    context: Option<Arc<str>>,
    _claim: Claim,
}

impl Lease {
    #[must_use]
    pub fn browser(&self) -> &Browser {
        &self.0.browser
    }

    /// Whether it ends with its last tab and leaves nothing behind.
    #[must_use]
    pub fn is_isolated(&self) -> bool {
        self.0.context.is_some()
    }

    /// # Errors
    /// When the browser is gone.
    pub async fn new_page(&self) -> Result<Page, PageError> {
        self.0.browser.new_page(self.0.context.as_deref()).await
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(context) = &self.context {
            self.browser.close_context(context);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Counts a user of a slot from before its browser starts, so that nobody ends it meanwhile.
struct Claim {
    slot: Arc<Slot>,
    owner: Browsers,
    profile: Option<String>,
}

impl Claim {
    fn new(owner: &Browsers, slot: Arc<Slot>, profile: Option<&str>) -> Self {
        slot.leases.fetch_add(1, Ordering::AcqRel);
        slot.uses.fetch_add(1, Ordering::AcqRel);
        Self {
            slot,
            owner: owner.clone(),
            profile: profile.map(str::to_owned),
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if self.slot.leases.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.owner
                .rest_later(Arc::clone(&self.slot), self.profile.is_some());
        }
    }
}

impl Browsers {
    #[must_use]
    pub fn new(options: BrowsersOptions) -> Self {
        Self(Arc::new(Inner {
            options,
            shared: Arc::default(),
            profiles: Mutex::default(),
            closed: AtomicBool::new(false),
            runtime: OnceLock::new(),
        }))
    }

    /// Removes what browsers left that ended with the server before this one.
    ///
    /// # Errors
    /// When a folder cannot be removed.
    pub async fn clean(&self) -> io::Result<()> {
        remove_folder(&self.runs()).await
    }

    fn runs(&self) -> PathBuf {
        self.0.options.folder.join("run")
    }

    #[must_use]
    pub fn install(&self) -> &Install {
        &self.0.options.install
    }

    #[must_use]
    pub fn setup_command(&self) -> &str {
        &self.0.options.setup_command
    }

    /// A context of its own that shares nothing: for a tab without a profile and for the encoder of
    /// recordings.
    ///
    /// # Errors
    /// When the browser cannot be had.
    pub async fn isolated(&self) -> Result<Lease, BrowserError> {
        let claim = Claim::new(self, Arc::clone(&self.0.shared), None);
        let browser = self.running(&claim.slot, None).await?;
        let context = browser.new_context().await?;
        Ok(Lease(Arc::new(Held {
            browser,
            context: Some(context),
            _claim: claim,
        })))
    }

    /// A profile's browser with its logins and cookies.
    ///
    /// # Errors
    /// When the browser cannot be had.
    pub async fn profile(&self, id: &str) -> Result<Lease, BrowserError> {
        let slot = Arc::clone(lock(&self.0.profiles).entry(id.to_owned()).or_default());
        let claim = Claim::new(self, slot, Some(id));
        let browser = self.running(&claim.slot, Some(id)).await?;
        Ok(Lease(Arc::new(Held {
            browser,
            context: None,
            _claim: claim,
        })))
    }

    async fn running(&self, slot: &Slot, profile: Option<&str>) -> Result<Browser, BrowserError> {
        self.0.runtime.get_or_init(Handle::current);
        let mut kept = slot.browser.lock().await;
        if self.0.closed.load(Ordering::Acquire) {
            return Err(BrowserError::Closed);
        }
        if let Some(browser) = &*kept {
            if !browser.is_closed() {
                return Ok(browser.clone());
            }
            // Its process may still hold the folder.
            browser.close().await;
            *kept = None;
        }
        let browser = self.start(profile).await?;
        // Given back once: after a crash they would be older than what the page did since.
        let cookies = std::mem::take(&mut *lock(&slot.cookies));
        if !cookies.is_empty()
            && let Err(error) = browser.set_cookies(&cookies).await
        {
            tracing::warn!(%error, "a preview profile lost its session cookies");
        }
        *kept = Some(browser.clone());
        Ok(browser)
    }

    async fn prepare(&self, profile: Option<&str>) -> Result<Prepared, BrowserError> {
        let options = &self.0.options;
        let executable = options.install.executable().await?;
        let unusable = |error: io::Error| BrowserError::Launch(error.to_string());
        let run = self.runs().join(uuid::Uuid::new_v4().simple().to_string());
        let downloads = run.join("downloads");
        private_folder(&downloads).await.map_err(unusable)?;
        let user_data = match profile {
            Some(id) => self.profile_folder(id),
            None => run.join("profile"),
        };
        private_folder(&user_data).await.map_err(unusable)?;
        let user_agent = identity::user_agent(VERSION);
        Ok(Prepared {
            arguments: launch::arguments(&user_data, user_agent.as_deref()),
            executable,
            run,
            downloads,
        })
    }

    async fn launched(
        &self,
        executable: &Path,
        arguments: Vec<OsString>,
    ) -> (PathBuf, Vec<OsString>) {
        match &self.0.options.launcher {
            Some(launcher) => launcher(executable.to_owned(), arguments).await,
            None => (executable.to_owned(), arguments),
        }
    }

    /// Why the browser did not start, in words that help.
    async fn refused(&self, executable: &Path, error: LaunchError) -> BrowserError {
        let command = &self.0.options.setup_command;
        let problem = host::diagnose(executable, &error.output, command).await;
        tracing::warn!(message = error.message, "the preview browser did not start");
        problem.map_or(BrowserError::Launch(error.message), BrowserError::Host)
    }

    /// A process that has nothing to do with the tabs. Whoever starts it ends it.
    pub(crate) async fn apart(&self, switches: &[&str]) -> Result<Process, BrowserError> {
        if self.0.closed.load(Ordering::Acquire) {
            return Err(BrowserError::Closed);
        }
        let mut prepared = self.prepare(None).await?;
        let switches = switches.iter().map(OsString::from);
        prepared.arguments.extend(switches);
        let executable = &prepared.executable;
        let (program, arguments) = self.launched(executable, prepared.arguments).await;
        match launch::start(&program, arguments, vec![prepared.run]).await {
            Ok(process) => Ok(process),
            Err(error) => Err(self.refused(executable, error).await),
        }
    }

    async fn start(&self, profile: Option<&str>) -> Result<Browser, BrowserError> {
        let prepared = self.prepare(profile).await?;
        let executable = &prepared.executable;
        let (program, arguments) = self.launched(executable, prepared.arguments).await;
        let release = os_release().await;
        let scripts = self.0.options.scripts.clone();
        let started = Browser::start(BrowserOptions {
            executable: &program,
            arguments,
            temporary: vec![prepared.run],
            downloads: prepared.downloads,
            page: Box::new(move |version| PageOptions {
                viewport: DEFAULT_SIZE,
                scale: RENDER_SCALE,
                identity: identity::chrome_identity(version, &release),
                scripts,
            }),
        });
        match started.await {
            Ok(browser) => Ok(browser),
            Err(error) => Err(self.refused(executable, error).await),
        }
    }

    fn profile_folder(&self, id: &str) -> PathBuf {
        let mut name = encode_component(id);
        if id == "." || id == ".." {
            name = name.replace('.', "%2E");
        }
        // Windows takes no "*" in a name.
        self.0
            .options
            .folder
            .join("profiles")
            .join(name.replace('*', "%2A"))
    }

    /// Ends a browser that nobody uses, some time from now.
    fn rest_later(&self, slot: Arc<Slot>, keep_cookies: bool) {
        let Some(runtime) = self.0.runtime.get() else {
            return;
        };
        if self.0.closed.load(Ordering::Acquire) {
            return;
        }
        let uses = slot.uses.load(Ordering::Acquire);
        let after = self.0.options.idle.unwrap_or(IDLE);
        runtime.spawn(async move {
            tokio::time::sleep(after).await;
            let mut kept = slot.browser.lock().await;
            let unused = slot.leases.load(Ordering::Acquire) == 0;
            if !unused || slot.uses.load(Ordering::Acquire) != uses {
                return;
            }
            let Some(browser) = kept.take() else {
                return;
            };
            if keep_cookies {
                let cookies = tokio::time::timeout(COOKIES_WITHIN, browser.session_cookies());
                match cookies.await {
                    Ok(Ok(cookies)) => *lock(&slot.cookies) = cookies,
                    _ => tracing::warn!("a preview profile lost its session cookies"),
                }
            }
            browser.close().await;
        });
    }

    /// Forgets everything of a profile. Its tabs end.
    ///
    /// # Errors
    /// When its folder cannot be removed.
    pub async fn clear_profile(&self, id: &str) -> io::Result<()> {
        if id == INCOGNITO {
            return Ok(());
        }
        let slot = Arc::clone(lock(&self.0.profiles).entry(id.to_owned()).or_default());
        let mut kept = slot.browser.lock().await;
        if let Some(browser) = kept.take() {
            browser.close().await;
        }
        lock(&slot.cookies).clear();
        remove_folder(&self.profile_folder(id)).await
    }

    /// The processes that run now, for measurements.
    #[must_use]
    pub fn processes(&self) -> Vec<u32> {
        let mut slots: Vec<_> = lock(&self.0.profiles).values().cloned().collect();
        slots.push(Arc::clone(&self.0.shared));
        slots
            .iter()
            .filter_map(|slot| slot.browser.try_lock().ok()?.as_ref()?.pid())
            .collect()
    }

    /// How long a browser without tabs stays, when that is not the usual time.
    pub(crate) fn idle(&self) -> Option<Duration> {
        self.0.options.idle
    }

    /// Ends every browser. No other starts.
    pub async fn close(&self) {
        self.0.closed.store(true, Ordering::Release);
        let mut slots: Vec<_> = lock(&self.0.profiles)
            .drain()
            .map(|(_, slot)| slot)
            .collect();
        slots.push(Arc::clone(&self.0.shared));
        let ending = slots.iter().map(|slot| async {
            if let Some(browser) = slot.browser.lock().await.take() {
                browser.close().await;
            }
        });
        futures_util::future::join_all(ending).await;
    }
}

/// Removes a folder a browser had. The browser's helper processes end a moment after it, on a busy
/// computer seconds after it, and hold their files on Windows until then, which nothing tells.
pub(crate) async fn remove_folder(path: &Path) -> io::Result<()> {
    const WITHIN: Duration = Duration::from_secs(10);
    const PAUSE: Duration = Duration::from_millis(50);
    // Access denied, shared by another process, folder not empty: all while a file is going.
    let held =
        |error: &io::Error| cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 145));
    let began = tokio::time::Instant::now();
    loop {
        match tokio::fs::remove_dir_all(path).await {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if held(&error) && began.elapsed() < WITHIN => {
                tokio::time::sleep(PAUSE).await;
            }
            other => return other,
        }
    }
}

/// Makes a folder that only the user can look into.
pub(crate) async fn private_folder(path: &Path) -> io::Result<()> {
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(path).await
}

/// The version of the system's kernel, which Chrome names on Linux.
async fn os_release() -> String {
    if !cfg!(target_os = "linux") {
        return String::new();
    }
    tokio::fs::read_to_string("/proc/sys/kernel/osrelease")
        .await
        .map(|release| release.trim().to_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_stays_below_the_folder_of_profiles() {
        let browsers = Browsers::new(BrowsersOptions {
            folder: PathBuf::from("base"),
            install: Install::with(Path::new("base"), None, IDLE),
            setup_command: String::new(),
            launcher: None,
            scripts: Vec::new(),
            idle: None,
        });
        let profiles = Path::new("base").join("profiles");
        for (id, name) in [
            ("default", "default"),
            ("..", "%2E%2E"),
            ("../../etc", "..%2F..%2Fetc"),
            ("a\\b:c", "a%5Cb%3Ac"),
            ("a*", "a%2A"),
        ] {
            assert_eq!(browsers.profile_folder(id), profiles.join(name));
        }
    }
}
