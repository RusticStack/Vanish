//! Chrome's headless shell of Chrome for Testing: one pinned version with its size and SHA-256,
//! downloaded on first use into Vanish's own folder. The user's own Chrome is never looked for.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};
use tokio::sync::watch;

/// Update the version, sizes and hashes from each chrome-headless-shell zip listed at
/// <https://googlechromelabs.github.io/chrome-for-testing/known-good-versions-with-downloads.json>.
/// Never pin below 156.0.8078.70: the shell has no CRLSet and older SPKI blocklists trust
/// compromised eMudhra intermediates (crrev.com/c/8627687).
pub const VERSION: &str = "159.0.8154.112";

const EXECUTABLE: &str = if cfg!(windows) {
    "chrome-headless-shell.exe"
} else {
    "chrome-headless-shell"
};
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const STAGING_STALE_AFTER: Duration = Duration::from_secs(60 * 60);
/// How long a caller waits for an install in progress. Tool calls of agents end near 60 s.
const WAIT: Duration = Duration::from_secs(45);

/// One archive of Chrome for Testing.
#[derive(Debug, Clone)]
pub struct Release {
    pub version: String,
    pub platform: String,
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
}

impl Release {
    /// The pinned archive for this computer; none where Chrome for Testing has no headless shell.
    #[must_use]
    pub fn pinned() -> Option<Self> {
        let (platform, bytes, sha256) = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("linux", "x86_64") => (
                "linux64",
                131_970_436,
                "698e182d4e1144476a76e1453057a7cd8b4a5532270ff8813942df620b02a802",
            ),
            ("linux", "aarch64") => (
                "linux-arm64",
                130_065_932,
                "c9133d3f2ab193c266b6b5611e65d30813c8168896e15d00440df4030757bd00",
            ),
            ("windows", "x86") => (
                "win32",
                119_836_995,
                "05114b94562f38218fcf7fc85ff58f88228f123c73680366206074f2b13dad92",
            ),
            // Windows on Arm runs the x64 build under emulation; there is no other.
            ("windows", "x86_64" | "aarch64") => (
                "win64",
                130_120_919,
                "7ad3b156ffc0c19e6cb6ecb2767c00b4d97496425d1792688e1a98bed58e8ccd",
            ),
            _ => return None,
        };
        Some(Self {
            version: VERSION.to_owned(),
            platform: platform.to_owned(),
            url: format!(
                "https://storage.googleapis.com/chrome-for-testing-public/{VERSION}/{platform}/chrome-headless-shell-{platform}.zip"
            ),
            bytes,
            sha256: sha256.to_owned(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstallError {
    #[error("Vanish could not install its headless browser: {0} Try again.")]
    Failed(String),
    #[error("Vanish is installing its headless browser ({0}). Try again in a minute.")]
    Installing(String),
    #[error(
        "Vanish's headless browser is not available on {}-{}: Chrome for Testing has no headless shell for it.",
        std::env::consts::OS,
        std::env::consts::ARCH
    )]
    Unsupported,
}

fn failed(detail: &str) -> InstallError {
    InstallError::Failed(detail.to_owned())
}

type Outcome = Result<PathBuf, InstallError>;

enum State {
    Idle,
    /// Runs on when nobody waits for it any more.
    Installing(watch::Receiver<Option<Outcome>>),
    /// The failure nobody saw yet: it is told once, then the next caller starts again.
    Failed(InstallError),
}

#[derive(Default)]
struct Progress {
    downloaded: AtomicU64,
    unpacking: AtomicBool,
}

struct Inner {
    root: PathBuf,
    release: Option<Release>,
    wait: Duration,
    state: Mutex<State>,
    progress: Progress,
}

/// The browser's program in `{base}/tools/chrome-headless-shell`.
#[derive(Clone)]
pub struct Install(Arc<Inner>);

impl Install {
    #[must_use]
    pub fn new(base: &Path) -> Self {
        Self::with(base, Release::pinned(), WAIT)
    }

    /// Another release or patience, for tests.
    #[must_use]
    pub fn with(base: &Path, release: Option<Release>, wait: Duration) -> Self {
        let mut root = base.join("tools").join("chrome-headless-shell");
        if let Some(release) = &release {
            root.push(&release.platform);
        }
        Self(Arc::new(Inner {
            root,
            release,
            wait,
            state: Mutex::new(State::Idle),
            progress: Progress::default(),
        }))
    }

    /// The program when it is there. Never downloads.
    #[must_use]
    pub fn installed(&self) -> Option<PathBuf> {
        let release = self.0.release.as_ref()?;
        let path = self.0.root.join(&release.version).join(EXECUTABLE);
        let info = fs::metadata(&path).ok()?;
        (info.is_file() && runs(&info)).then_some(path)
    }

    /// The program; the first call installs it. After a while a caller gets the progress as an
    /// error, and the install goes on.
    ///
    /// # Errors
    /// When the install failed or still runs, or this computer has no such browser.
    pub async fn executable(&self) -> Outcome {
        let Some(release) = &self.0.release else {
            return Err(InstallError::Unsupported);
        };
        let mut done = {
            let mut state = self.0.state();
            match &*state {
                State::Installing(done) => done.clone(),
                State::Failed(error) => {
                    let error = error.clone();
                    *state = State::Idle;
                    return Err(error);
                }
                State::Idle => {
                    if let Some(path) = self.installed() {
                        return Ok(path);
                    }
                    let (finished, done) = watch::channel(None);
                    self.0.progress.downloaded.store(0, Ordering::Relaxed);
                    self.0.progress.unpacking.store(false, Ordering::Relaxed);
                    *state = State::Installing(done.clone());
                    let inner = Arc::clone(&self.0);
                    let release = release.clone();
                    tokio::task::spawn_blocking(move || {
                        let outcome = install(&inner.root, &release, &inner.progress);
                        if let Err(error) = &outcome {
                            tracing::warn!(%error, "the preview browser was not installed");
                        }
                        *inner.state() = match &outcome {
                            Ok(_) => State::Idle,
                            Err(error) => State::Failed(error.clone()),
                        };
                        finished.send_replace(Some(outcome));
                    });
                    done
                }
            }
        };
        let waited = tokio::time::timeout(self.0.wait, done.wait_for(Option::is_some)).await;
        match waited {
            Ok(Ok(outcome)) => {
                let outcome = outcome
                    .clone()
                    .unwrap_or_else(|| Err(failed("The install stopped.")));
                if let Err(error) = &outcome {
                    let mut state = self.0.state();
                    if matches!(&*state, State::Failed(kept) if kept == error) {
                        *state = State::Idle;
                    }
                }
                outcome
            }
            Ok(Err(_)) => {
                *self.0.state() = State::Idle;
                Err(failed("The install stopped."))
            }
            Err(_) => Err(InstallError::Installing(
                self.0.progress.text(release.bytes),
            )),
        }
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Progress {
    fn text(&self, total: u64) -> String {
        if self.unpacking.load(Ordering::Relaxed) {
            return "unpacking".to_owned();
        }
        let megabytes = |bytes: u64| (bytes + 500_000) / 1_000_000;
        format!(
            "{} of {} MB downloaded",
            megabytes(self.downloaded.load(Ordering::Relaxed)),
            megabytes(total)
        )
    }
}

fn install(root: &Path, release: &Release, progress: &Progress) -> Outcome {
    let unsaved = |error: io::Error| {
        tracing::warn!(%error, "the preview browser could not be saved");
        failed("Could not save the browser in Vanish's folder.")
    };
    fs::create_dir_all(root).map_err(unsaved)?;
    // Beside its destination, so that publishing is one rename.
    let staging = Staging::new(root).map_err(unsaved)?;
    let archive = staging.0.join("download.zip");
    let unpacked = staging.0.join("browser");
    download(release, &archive, progress)?;
    progress.unpacking.store(true, Ordering::Relaxed);
    unpack(release, &archive, &unpacked)?;
    let destination = root.join(&release.version);
    match fs::remove_dir_all(&destination) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(unsaved(error)),
        _ => {}
    }
    fs::rename(&unpacked, &destination).map_err(unsaved)?;
    drop(staging);
    remove_old(root, &release.version);
    Ok(destination.join(EXECUTABLE))
}

/// A folder for one install; removed with it.
struct Staging(PathBuf);

impl Staging {
    fn new(root: &Path) -> io::Result<Self> {
        let path = root.join(format!(".install-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            tracing::warn!(%error, "an install folder of the preview browser was left behind");
        }
    }
}

fn download(release: &Release, archive: &Path, progress: &Progress) -> Result<(), InstallError> {
    let unreachable = |error: &dyn std::fmt::Display| {
        tracing::warn!(%error, "the preview browser could not be downloaded");
        failed(
            "The download from storage.googleapis.com failed. Check this machine's network access.",
        )
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .user_agent("vanish")
        .build()
        .into();
    let mut response = agent
        .get(&release.url)
        .header("accept-encoding", "identity")
        .call()
        .map_err(|error| unreachable(&error))?;
    let header = |name: &str| {
        let value = response.headers().get(name)?.to_str().ok()?;
        Some(value.trim().to_ascii_lowercase())
    };
    let plain = header("content-encoding").is_none_or(|encoding| encoding == "identity");
    if plain && header("content-length").is_some_and(|length| length != release.bytes.to_string()) {
        return Err(failed(
            "The download size did not match the pinned release.",
        ));
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(archive).map_err(|error| unreachable(&error))?;
    let mut body = response
        .body_mut()
        .with_config()
        .limit(release.bytes + 1)
        .reader();
    let mut hash = Sha256::new();
    let mut chunk = vec![0; 64 * 1024];
    let mut received = 0;
    loop {
        let read = match body.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(unreachable(&error)),
        };
        received += read as u64;
        progress.downloaded.store(received, Ordering::Relaxed);
        if received > release.bytes {
            return Err(failed("The download was larger than the pinned release."));
        }
        hash.update(&chunk[..read]);
        file.write_all(&chunk[..read])
            .map_err(|error| unreachable(&error))?;
    }
    if received != release.bytes || hex(&hash.finalize()) != release.sha256 {
        return Err(failed(
            "The download failed its size or SHA-256 check. Nothing was installed.",
        ));
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a String cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn unpack(release: &Release, archive: &Path, destination: &Path) -> Result<(), InstallError> {
    let broken = |error: &dyn std::fmt::Display| {
        tracing::warn!(%error, "the preview browser could not be unpacked");
        failed("Could not unpack the browser. Check free disk space in Vanish's folder.")
    };
    let unsafe_entry = || failed("The archive contains an unexpected or unsafe entry.");
    let file = File::open(archive).map_err(|error| broken(&error))?;
    let mut archive =
        zip::ZipArchive::new(io::BufReader::new(file)).map_err(|error| broken(&error))?;
    fs::create_dir(destination).map_err(|error| broken(&error))?;
    let root = format!("chrome-headless-shell-{}/", release.platform);
    let mut found = false;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| broken(&error))?;
        let name = String::from_utf8(entry.name_raw().to_vec()).map_err(|_| unsafe_entry())?;
        let folder = name.ends_with('/');
        let relative = name.strip_prefix(&root).ok_or_else(unsafe_entry)?;
        let kind = entry.unix_mode().unwrap_or(0) & 0o170_000;
        let expected = if folder { 0o040_000 } else { 0o100_000 };
        if !is_plain(relative)
            || !(kind == 0 || kind == expected)
            || entry.encrypted()
            || !matches!(
                entry.compression(),
                zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
            )
        {
            return Err(unsafe_entry());
        }
        let target = destination.join(relative);
        if folder {
            fs::create_dir_all(&target).map_err(|error| broken(&error))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| broken(&error))?;
        }
        let mut file = File::create_new(&target).map_err(|error| broken(&error))?;
        io::copy(&mut entry, &mut file).map_err(|error| broken(&error))?;
        // The program and its libraries carry their right to run in the archive.
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode().map(|mode| mode & 0o777)
            && mode != 0
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(mode))
                .map_err(|error| broken(&error))?;
        }
        found |= relative == EXECUTABLE;
    }
    if !found {
        return Err(failed(
            "The archive does not contain chrome-headless-shell.",
        ));
    }
    Ok(())
}

/// Whether a name of the archive stays below the folder it is unpacked into, on every system.
fn is_plain(relative: &str) -> bool {
    let path = relative.strip_suffix('/').unwrap_or(relative);
    path.is_empty()
        || path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.contains(['\\', ':', '\0']))
}

/// Other servers of this computer may still use the newest other version, or a folder that was
/// touched within the last hour.
fn remove_old(root: &Path, version: &str) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name != version)
        .collect();
    let previous = names
        .iter()
        .filter(|name| !name.starts_with('.'))
        .max_by_key(|name| numbers(name));
    for name in names.iter().filter(|name| Some(*name) != previous) {
        let path = root.join(name);
        if name.starts_with(".install-") {
            let age = fs::metadata(&path)
                .and_then(|info| info.modified())
                .ok()
                .and_then(|at| SystemTime::now().duration_since(at).ok());
            if age.is_none_or(|age| age < STAGING_STALE_AFTER) {
                continue;
            }
        }
        let removed = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = removed {
            tracing::warn!(%error, name, "an old preview browser could not be removed");
        }
    }
}

fn numbers(version: &str) -> Vec<u64> {
    version
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

#[cfg(unix)]
fn runs(info: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    info.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn runs(_info: &fs::Metadata) -> bool {
    true
}
