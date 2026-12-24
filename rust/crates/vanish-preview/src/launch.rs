//! Starts and ends the browser process.
//!
//! The server talks to it over two pipes only this process holds, never over a port: no other
//! program and no page can reach them, and the browser ends itself when they close, which they
//! also do when the server crashes.

use std::ffi::OsString;
use std::io::{PipeReader, PipeWriter, Read as _};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::Deserialize;
use tokio::process::{Child, Command};
use tokio::sync::{Notify, watch};

use crate::browsers::remove_folder;
use crate::cdp::{Connection, Nothing};

const START_WITHIN: Duration = Duration::from_secs(180);
const CLOSE_WITHIN: Duration = Duration::from_secs(10);
/// What the browser last wrote to its error output, for the reason it did not start.
const KEPT_OUTPUT: usize = 16 * 1024;

const DISABLED_FEATURES: &[&str] = &[
    "AvoidUnnecessaryBeforeUnloadCheckSync",
    "DestroyProfileOnBrowserClose",
    "DialMediaRouteProvider",
    "GlobalMediaControls",
    "HttpsUpgrades",
    "LensOverlay",
    "MediaRouter",
    "PaintHolding",
    "ThirdPartyStoragePartitioning",
    "BlockOriginHeaderModificationOnRedirect",
    "AvoidCorsURLLoaderRestartOnRedirect",
    "Translate",
    "AutoDeElevate",
    "OptimizationHints",
    "NetworkTimeServiceQuerying",
    "AimEnabled",
];

/// Playwright 1.64.1's switches for Chromium, less those of other browsers and of the Mac.
const SWITCHES: &[&str] = &[
    "--disable-field-trial-config",
    "--disable-background-networking",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-back-forward-cache",
    "--disable-breakpad",
    "--disable-client-side-phishing-detection",
    "--disable-component-extensions-with-background-pages",
    "--disable-component-update",
    "--no-default-browser-check",
    "--disable-default-apps",
    "--disable-dev-shm-usage",
    "--disable-extensions",
    "--enable-features=CDPScreenshotNewSurface",
    "--allow-pre-commit-input",
    "--disable-hang-monitor",
    "--disable-ipc-flooding-protection",
    "--disable-popup-blocking",
    "--disable-prompt-on-repost",
    "--disable-renderer-backgrounding",
    "--force-color-profile=srgb",
    "--metrics-recording-only",
    "--no-first-run",
    "--password-store=basic",
    "--no-service-autorun",
    "--disable-search-engine-choice-screen",
    "--unsafely-disable-devtools-self-xss-warnings",
    "--disable-infobars",
    "--disable-sync",
    "--enable-unsafe-swiftshader",
    "--headless",
    "--hide-scrollbars",
    "--mute-audio",
    "--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4",
    "--disable-gpu",
    "--force-device-scale-factor=2",
    "--disable-blink-features=AutomationControlled",
    "--no-startup-window",
    "--remote-debugging-pipe",
];

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct LaunchError {
    pub message: String,
    /// What the browser wrote before it ended.
    pub output: String,
}

/// The switches of every start. There is no way to add `--no-sandbox`.
#[must_use]
pub fn arguments(user_data: &Path, user_agent: Option<&str>) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = SWITCHES.iter().map(OsString::from).collect();
    arguments.push(format!("--disable-features={}", DISABLED_FEATURES.join(",")).into());
    if let Some(user_agent) = user_agent {
        arguments.push(format!("--user-agent={user_agent}").into());
    }
    let mut folder = OsString::from("--user-data-dir=");
    folder.push(user_data);
    arguments.push(folder);
    arguments
}

pub struct Process {
    pub connection: Connection,
    pub version: Version,
    pid: Option<u32>,
    stop: Arc<Notify>,
    /// The outer value is there once the browser has ended and its folders are removed.
    ended: watch::Receiver<Option<Option<ExitStatus>>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub product: String,
    pub user_agent: String,
}

#[derive(Clone, Default)]
struct Output(Arc<Mutex<String>>);

impl Output {
    fn follow(&self, mut from: PipeReader) -> std::io::Result<()> {
        let kept = Arc::clone(&self.0);
        std::thread::Builder::new()
            .name("browser-errors".to_owned())
            .spawn(move || {
                let mut chunk = [0; 4096];
                while let Ok(read) = from.read(&mut chunk) {
                    if read == 0 {
                        return;
                    }
                    let text = String::from_utf8_lossy(chunk.get(..read).unwrap_or_default());
                    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                    kept.push_str(&text);
                    if kept.len() > KEPT_OUTPUT {
                        let mut cut = kept.len() - KEPT_OUTPUT / 2;
                        while !kept.is_char_boundary(cut) {
                            cut += 1;
                        }
                        kept.drain(..cut);
                    }
                }
            })?;
        Ok(())
    }

    fn text(&self) -> String {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

async fn remove_folders(folders: &[PathBuf]) {
    for folder in folders {
        if let Err(error) = remove_folder(folder).await {
            tracing::debug!(%error, "a folder of the preview browser stays until the next start");
        }
    }
}

/// Starts the browser and waits until it answers.
///
/// # Errors
/// When it cannot be started or ends at once; the caller finds out why from its output.
pub async fn start(
    executable: &Path,
    arguments: Vec<OsString>,
    temporary: Vec<PathBuf>,
) -> Result<Process, LaunchError> {
    let output = Output::default();
    let failed = |message: String| LaunchError {
        message,
        output: output.text(),
    };
    let begin = || {
        let (child, from_browser, to_browser, errors) = spawn(executable, arguments)?;
        output.follow(errors)?;
        Ok::<_, std::io::Error>((child, Connection::open(from_browser, to_browser)?))
    };
    let (child, connection) = match begin() {
        Ok(begun) => begun,
        Err(error) => {
            remove_folders(&temporary).await;
            return Err(failed(error.to_string()));
        }
    };
    let mut process = Process::watch(child, connection, temporary);
    let version = process
        .connection
        .root()
        .call::<Version>("Browser.getVersion", Nothing {});
    match tokio::time::timeout(START_WITHIN, version).await {
        Ok(Ok(version)) => {
            process.version = version;
            Ok(process)
        }
        Ok(Err(_)) => {
            let status = process.end().await;
            Err(failed(match status {
                Some(status) => format!("The browser ended while it started ({status})."),
                None => "The browser ended while it started.".to_owned(),
            }))
        }
        Err(_) => {
            process.stop.notify_one();
            process.end().await;
            Err(failed("The browser did not start in time.".to_owned()))
        }
    }
}

impl Process {
    /// The process itself is watched too: on Windows a program started at the same moment may
    /// hold the pipes open after the browser is gone.
    fn watch(mut child: Child, connection: Connection, temporary: Vec<PathBuf>) -> Self {
        let pid = child.id();
        let stop = Arc::new(Notify::new());
        let (sender, ended) = watch::channel(None);
        let (stopping, pipes) = (Arc::clone(&stop), connection.clone());
        tokio::spawn(async move {
            let status = tokio::select! {
                status = child.wait() => status.ok(),
                () = stopping.notified() => {
                    if let Err(error) = child.kill().await {
                        tracing::warn!(%error, "the preview browser could not be ended");
                    }
                    None
                }
            };
            pipes.close();
            remove_folders(&temporary).await;
            sender.send_replace(Some(status));
        });
        Self {
            connection,
            version: Version {
                product: String::new(),
                user_agent: String::new(),
            },
            pid,
            stop,
            ended,
        }
    }

    /// Asks the browser to end, so that it writes its profile, and makes it when it does not. Takes
    /// twice `CLOSE_WITHIN` at most: a busy Windows needs seconds even for a killed process.
    pub async fn close(&self) {
        self.connection.root().post("Browser.close", Nothing {});
        self.end().await;
    }

    async fn end(&self) -> Option<ExitStatus> {
        let mut ended = self.ended.clone();
        if let Ok(status) =
            tokio::time::timeout(CLOSE_WITHIN, ended.wait_for(Option::is_some)).await
        {
            return status.ok().and_then(|status| status.flatten());
        }
        self.stop.notify_one();
        if tokio::time::timeout(CLOSE_WITHIN, ended.wait_for(Option::is_some))
            .await
            .is_err()
        {
            tracing::warn!(pid = self.pid, "the preview browser is still ending");
        }
        None
    }

    #[must_use]
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }
}

impl Drop for Process {
    /// The browser ends when its pipe closes.
    fn drop(&mut self) {
        self.connection.close();
    }
}

type Spawned = (Child, PipeReader, PipeWriter, PipeReader);

#[cfg(windows)]
fn spawn(executable: &Path, mut arguments: Vec<OsString>) -> std::io::Result<Spawned> {
    use std::os::windows::io::AsRawHandle as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // One start at a time, so that no other start of this crate inherits these ends.
    static STARTING: Mutex<()> = Mutex::new(());
    let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);

    let (commands, to_browser) = std::io::pipe()?;
    let (from_browser, answers) = std::io::pipe()?;
    let (errors, error_end) = std::io::pipe()?;
    arguments.push(
        format!(
            "--remote-debugging-io-pipes={},{}",
            commands.as_raw_handle() as usize,
            answers.as_raw_handle() as usize
        )
        .into(),
    );
    let mut command = Command::new(executable);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(error_end)
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true);
    let child = {
        let _commands = crate::sys::Inherited::new(&commands)?;
        let _answers = crate::sys::Inherited::new(&answers)?;
        command.spawn()?
    };
    Ok((child, from_browser, to_browser, errors))
}

/// The browser reads its commands from file 3 and writes to file 4. The shell moves the pipes
/// there and becomes the browser.
#[cfg(unix)]
fn spawn(executable: &Path, arguments: Vec<OsString>) -> std::io::Result<Spawned> {
    let (commands, to_browser) = std::io::pipe()?;
    let (from_browser, answers) = std::io::pipe()?;
    let (errors, error_end) = std::io::pipe()?;
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg("exec \"$@\" 3<&0 4>&1 </dev/null >/dev/null")
        .arg("sh")
        .arg(executable)
        .args(arguments)
        .stdin(Stdio::from(commands))
        .stdout(Stdio::from(answers))
        .stderr(error_end)
        .kill_on_drop(true);
    let child = command.spawn()?;
    Ok((child, from_browser, to_browser, errors))
}
