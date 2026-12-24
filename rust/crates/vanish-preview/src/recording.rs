//! A video of a tab. A blank page of a browser context of its own encodes it: the browser is there
//! already, and no other program has to be.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::json;
use serde_json::value::RawValue;
use tokio::sync::watch;
use vanish_contracts::PreviewAutomationRecordingArtifact;

use crate::browsers::Lease;
use crate::cdp::{Events, Ignored, Nothing};
use crate::error::OperationError;
use crate::page::{MAIN, Observer, OwnSession, Page, PageError, PageEvent, World};
use crate::tabs::{Needed, Service, Tab};
use crate::time::iso_now;
use crate::viewer::{AGAIN, Format, capture_encoded};

/// How long a recorded pointer moves to its target; actions wait for it.
pub(crate) const GLIDE: Duration = Duration::from_millis(300);
/// The most a message can carry as an attachment.
pub const MAX_BYTES: u64 = 50 * 1024 * 1024;
const ENCODER: &str = include_str!("recordingEncoder.js");
const QUALITY: u32 = 90;
/// A video of this size is taken as a download, not in pieces of text.
const DOWNLOAD_BYTES: u64 = 8 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5);
const SETTLE_TIMEOUT: Duration = Duration::from_secs(2);
const PICTURE_TIMEOUT: Duration = Duration::from_secs(3);
const FINAL_TIMEOUT: Duration = Duration::from_secs(1);

/// Who began a recording; the other one neither ends it nor gets its video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recorder {
    Agent,
    User,
}

pub(crate) struct Recording {
    pub(crate) by: Recorder,
    encoder: Page,
    _lease: Lease,
    _needed: Needed,
    session: OwnSession,
    pub(crate) started_at: String,
    crashed: AtomicBool,
    frames: Mutex<Frames>,
    /// Whether the encoder has a picture that it did not take yet.
    busy: watch::Sender<bool>,
    downloads: Mutex<Option<tokio::sync::oneshot::Sender<crate::browser::Download>>>,
    tab: Weak<Tab>,
    this: Weak<Self>,
}

#[derive(Default)]
struct Frames {
    /// The newest picture, and the width of the page in it.
    next: Option<(String, u32)>,
    stopped: bool,
}

#[derive(Deserialize)]
struct Video {
    #[serde(rename = "mimeType")]
    mime_type: Option<String>,
    count: u32,
    bytes: u64,
}

struct Listener(Weak<Recording>);

impl Events for Listener {
    fn event(&self, method: &str, params: &RawValue) {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Frame {
            data: String,
            session_id: i64,
        }
        if method != "Page.screencastFrame" {
            return;
        }
        if let (Some(recording), Ok(frame)) = (
            self.0.upgrade(),
            serde_json::from_str::<Frame>(params.get()),
        ) {
            // The browser withholds pictures until it hears of the last ones, so it does at once and
            // a slow encoder goes on with the newest.
            recording.session.post(
                "Page.screencastFrameAck",
                json!({ "sessionId": frame.session_id }),
            );
            recording.painted(frame.data);
        }
    }
}

impl Observer for Listener {
    fn page(&self, event: PageEvent<'_>) {
        let Some(recording) = self.0.upgrade() else {
            return;
        };
        match event {
            PageEvent::Crashed | PageEvent::Closed => {
                recording.crashed.store(true, Ordering::Release);
                recording.session.post("Page.stopScreencast", Nothing {});
            }
            PageEvent::Download(download) => {
                if let Some(waiting) = lock(&recording.downloads).take() {
                    // Nobody waits any more.
                    let _ = waiting.send(download);
                }
            }
            _ => {}
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn crashed(when: &str) -> OperationError {
    OperationError::failed(format!(
        "The recorder crashed {when}. Start a new recording."
    ))
}

impl Recording {
    /// The recording of a tab: the one that runs, or a new one.
    pub(crate) async fn start(
        service: &Service,
        tab: &Arc<Tab>,
        by: Recorder,
    ) -> Result<Arc<Self>, OperationError> {
        let _turn = tab.capture.lock().await;
        let running = tab.state().recording.clone();
        if let Some(running) = running {
            if running.by != by {
                return Err(OperationError::failed(match running.by {
                    Recorder::Agent => "An agent records this tab already.",
                    Recorder::User => {
                        "The user is recording this tab. Open another tab to record it."
                    }
                }));
            }
            if running.crashed.load(Ordering::Acquire) {
                tab.state().recording = None;
                running.discard();
                return Err(crashed("during the recording"));
            }
            return Ok(running);
        }
        let lease = service.browsers.isolated().await?;
        let encoder = lease.new_page().await?;
        let ready = Self::begin(service, tab, &encoder, lease, by).await;
        if ready.is_err() {
            encoder.close(false);
        }
        ready
    }

    async fn begin(
        service: &Service,
        tab: &Arc<Tab>,
        encoder: &Page,
        lease: Lease,
        by: Recorder,
    ) -> Result<Arc<Self>, OperationError> {
        let options = json!({
            "frameRate": service.profiles.frame_rate(),
            "glideMs": u64::try_from(GLIDE.as_millis()).unwrap_or(u64::MAX),
            "maxBytes": MAX_BYTES,
        });
        let world = encoder.world(MAIN, World::Main).await?;
        world
            .evaluate::<()>(&format!("({ENCODER})({options}), null"))
            .await?;
        let session = tab.page.new_session().await?;
        let recording = Arc::new_cyclic(|this| Self {
            by,
            encoder: encoder.clone(),
            _lease: lease,
            _needed: tab.painting.need(),
            session,
            started_at: iso_now(),
            crashed: AtomicBool::new(false),
            frames: Mutex::default(),
            busy: watch::Sender::new(false),
            downloads: Mutex::default(),
            tab: Arc::downgrade(tab),
            this: this.clone(),
        });
        encoder.observe(Arc::new(Listener(recording.this.clone())));
        // An idle page draws nothing, so the first picture is taken.
        let first =
            capture_encoded(tab.page.session(), Format::Jpeg(QUALITY), PICTURE_TIMEOUT).await?;
        recording.frame(&first, tab.page.layout().width).await?;
        recording
            .session
            .listen(Arc::new(Listener(recording.this.clone())));
        recording.cast().await?;
        if recording.crashed.load(Ordering::Acquire) {
            return Err(crashed("while the recording started"));
        }
        let mut state = tab.state();
        if state.closing {
            return Err(OperationError::failed(
                "The tab closed while the recording started.",
            ));
        }
        state.recording = Some(Arc::clone(&recording));
        drop(state);
        Ok(recording)
    }

    fn cast(&self) -> crate::cdp::Answer<Ignored> {
        self.session.call(
            "Page.startScreencast",
            json!({ "format": "jpeg", "quality": QUALITY, "everyNthFrame": 1 }),
        )
    }

    /// Takes no pictures while a snapshot is taken.
    pub(crate) fn hold(&self) {
        self.session.post("Page.stopScreencast", Nothing {});
    }

    /// The browser refuses pictures while one page takes the place of another, so it is asked until
    /// it does not.
    pub(crate) fn go_on(&self) {
        let (Some(tab), Some(recording)) = (self.tab.upgrade(), self.this.upgrade()) else {
            return;
        };
        let runtime = tab.runtime.clone();
        runtime.spawn(async move {
            while let Some(started) = recording.cast_unless_held(&tab) {
                match started.await {
                    Err(error) if !error.is_closed() => tokio::time::sleep(AGAIN).await,
                    _ => return,
                }
            }
        });
    }

    fn cast_unless_held(&self, tab: &Tab) -> Option<crate::cdp::Answer<Ignored>> {
        // Locked until the command is sent: a snapshot that begins now stops the pictures after it.
        let state = tab.state();
        let over = self.crashed.load(Ordering::Acquire) || lock(&self.frames).stopped;
        (state.captures == 0 && !over).then(|| self.cast())
    }

    fn painted(&self, data: String) {
        let Some(tab) = self.tab.upgrade() else {
            return;
        };
        {
            let mut frames = lock(&self.frames);
            if frames.stopped {
                return;
            }
            frames.next = Some((data, tab.page.layout().width));
        }
        if self.busy.send_replace(true) {
            return;
        }
        let Some(recording) = self.this.upgrade() else {
            return;
        };
        tab.runtime.spawn(async move {
            loop {
                let next = {
                    let mut frames = lock(&recording.frames);
                    let next = frames.next.take();
                    if next.is_none() {
                        recording.busy.send_replace(false);
                    }
                    next
                };
                let Some((data, width)) = next else { return };
                // An encoder that takes no more has all it can keep.
                let full = matches!(recording.frame(&data, width).await, Ok(false));
                if full || recording.crashed.load(Ordering::Acquire) {
                    lock(&recording.frames).stopped = true;
                    recording.hold();
                }
            }
        });
    }

    async fn call<T: serde::de::DeserializeOwned>(
        &self,
        function: &str,
        arguments: Vec<crate::page::Argument<'_>>,
    ) -> Result<T, PageError> {
        let world = self.encoder.world(MAIN, World::Main).await?;
        world.call(function, arguments).await
    }

    async fn frame(&self, data: &str, width: u32) -> Result<bool, PageError> {
        self.call(
            "(data, width) => __vanishRecorder.frame(data, width)",
            vec![data.into(), width.into()],
        )
        .await
    }

    /// Draws the agent's pointer. The returned answer comes when it begins to move.
    pub(crate) fn cursor(
        &self,
        x: f64,
        y: f64,
        click: bool,
    ) -> impl Future<Output = Result<Ignored, crate::cdp::CdpError>> + Send + 'static {
        self.encoder.session().call::<Ignored>(
            "Runtime.evaluate",
            json!({ "expression": format!("__vanishRecorder.cursor({x}, {y}, {click})") }),
        )
    }

    /// Ends a recording nobody wants.
    pub(crate) fn discard(&self) {
        {
            let mut frames = lock(&self.frames);
            frames.stopped = true;
            frames.next = None;
        }
        self.hold();
        self.encoder.close(false);
    }

    /// Ends the recording of a tab and saves it in a folder, under a name that begins with `owner`.
    pub(crate) async fn stop(
        tab: &Tab,
        by: Recorder,
        folder: &Path,
        owner: &str,
    ) -> Result<PreviewAutomationRecordingArtifact, OperationError> {
        let _turn = tab.capture.lock().await;
        let running = tab.state().recording.clone();
        let Some(recording) = running.filter(|recording| recording.by == by) else {
            return Err(OperationError::NotRecording(
                "No recording is active for this tab.".to_owned(),
            ));
        };
        let before = recording.crashed.load(Ordering::Acquire);
        let saved = if before {
            Err(crashed("during the recording"))
        } else {
            recording.finish(tab, folder, owner).await
        };
        tab.state().recording = None;
        recording.discard();
        match saved {
            Err(_) if !before && recording.crashed.load(Ordering::Acquire) => {
                Err(crashed("while the recording was finishing"))
            }
            saved => saved,
        }
    }

    async fn finish(
        &self,
        tab: &Tab,
        folder: &Path,
        owner: &str,
    ) -> Result<PreviewAutomationRecordingArtifact, OperationError> {
        let stopped = self
            .session
            .call::<Ignored>("Page.stopScreencast", Nothing {});
        // The answer comes after the last picture.
        if tokio::time::timeout(SETTLE_TIMEOUT, stopped).await.is_err() {
            return Err(OperationError::failed(
                "The recording's screencast stop timed out; the recording was discarded.",
            ));
        }
        // The sender is in `self`.
        let _ = self.busy.subscribe().wait_for(|busy| !busy).await;
        // The browser can miss the last change of a page that goes idle.
        if tab.state().dialog.is_none() {
            let last = async {
                tab.page.settle(2).await?;
                let format = Format::Jpeg(QUALITY);
                let data = capture_encoded(tab.page.session(), format, PICTURE_TIMEOUT).await?;
                self.frame(&data, tab.page.layout().width).await
            };
            // Without it the video ends with the picture before.
            let _ = tokio::time::timeout(FINAL_TIMEOUT, last).await;
        }
        let video: Video = self.call("() => __vanishRecorder.stop()", vec![]).await?;
        if video.bytes > MAX_BYTES {
            return Err(OperationError::RecordingTooLarge(
                "The recording is larger than the attachment limit.".to_owned(),
            ));
        }
        let Some(mime_type) = video.mime_type.as_deref().filter(|_| video.bytes > 0) else {
            return Err(OperationError::failed("The recording captured no frames."));
        };
        let extension = if mime_type.starts_with("video/mp4") {
            "mp4"
        } else {
            "webm"
        };
        let id = format!("{owner}-{}-{extension}", uuid::Uuid::new_v4());
        let path = folder.join(format!("{id}.{extension}"));
        let unsaved = |error: std::io::Error| {
            OperationError::failed(format!("The recording could not be saved: {error}"))
        };
        tokio::fs::create_dir_all(folder).await.map_err(unsaved)?;
        if video.bytes >= DOWNLOAD_BYTES {
            self.download(&path, video.bytes).await?;
        } else {
            let data = self.read(&video).await?;
            tokio::fs::write(&path, data).await.map_err(unsaved)?;
        }
        Ok(PreviewAutomationRecordingArtifact {
            id,
            tab_id: tab.id.clone(),
            path: path.to_string_lossy().into_owned(),
            mime_type: mime_type.split(';').next().unwrap_or(mime_type).to_owned(),
            size_bytes: i64::try_from(video.bytes).unwrap_or(i64::MAX),
            created_at: iso_now(),
        })
    }

    async fn read(&self, video: &Video) -> Result<Vec<u8>, OperationError> {
        let incomplete = || OperationError::failed("The recording transfer is incomplete.");
        let mut data = Vec::new();
        for index in 0..video.count {
            let chunk: String = self
                .call("index => __vanishRecorder.chunk(index)", vec![index.into()])
                .await?;
            data.extend(STANDARD.decode(chunk).map_err(|_| incomplete())?);
        }
        if data.len() as u64 != video.bytes {
            return Err(incomplete());
        }
        Ok(data)
    }

    async fn download(&self, path: &Path, bytes: u64) -> Result<(), OperationError> {
        let incomplete = || OperationError::failed("The recording download is incomplete.");
        let (sender, receiver) = tokio::sync::oneshot::channel();
        *lock(&self.downloads) = Some(sender);
        let saved = async {
            self.call::<()>(
                "() => { __vanishRecorder.download(); return null; }",
                vec![],
            )
            .await?;
            let mut download = receiver.await.map_err(|_| incomplete())?;
            let mut transfer = download.transfer();
            while transfer.ended.is_none() {
                transfer = download.changed().await.ok_or_else(incomplete)?;
            }
            Ok::<_, OperationError>(download.path)
        };
        let from = tokio::time::timeout(DOWNLOAD_TIMEOUT, saved)
            .await
            .map_err(|_| incomplete())??;
        let whole = tokio::fs::metadata(&from)
            .await
            .is_ok_and(|file| file.len() == bytes);
        if !whole {
            // A leftover of the browser's own folder, which goes with it.
            return Err(incomplete());
        }
        if tokio::fs::rename(&from, path).await.is_ok() {
            return Ok(());
        }
        // Another disk: first beside its place, so that no half video ever has the name.
        let beside = path.with_extension("partial");
        let copied = async {
            tokio::fs::copy(&from, &beside).await?;
            tokio::fs::rename(&beside, path).await?;
            tokio::fs::remove_file(&from).await
        };
        copied.await.map_err(|error: std::io::Error| {
            OperationError::failed(format!("The recording could not be saved: {error}"))
        })
    }
}
