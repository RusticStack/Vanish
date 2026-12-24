//! What an agent sees of a page: its text, its accessibility tree with a name for each element, what
//! it logged and requested, and a picture.

use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::join_all;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use tokio::time::Instant;
use vanish_contracts::PreviewAutomationSnapshotStage as Stage;
use vanish_contracts::{
    PreviewAutomationSnapshot, PreviewAutomationSnapshotFullScreenshot,
    PreviewAutomationSnapshotMetadata, PreviewAutomationSnapshotMetadataScreenshot,
    PreviewAutomationSnapshotScreenshot, lit,
};

use super::mask::{Dotted, tree_without_data};
use crate::browsers::RENDER_SCALE;
use crate::error::OperationError;
use crate::page::{FrameKey, MAIN, Progress, Size, World};
use crate::tabs::{Service, Tab};
use crate::text;
use crate::viewer::{Format, capture_encoded, encoded_size, shrink};

const STATE: &str = include_str!("pageState.js");
/// Passwords and other text shown as dots, as it is and as a tree writes it.
const MASKED: &str = include_str!("maskedText.js");
const TEXT_LIMIT: usize = 20_000;
const MAX_WIDTH: f64 = 1280.0;
/// The whole snapshot, a second try included. Callers wait five seconds longer.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Two tries fit in the whole time.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(3);
const FRAME_TIMEOUT: Duration = Duration::from_secs(1);
/// Left for the second look at the hidden values.
const AFTER_TREE: Duration = Duration::from_secs(2);
const TOO_LONG: &str = "A password field holds a value too long to hide, so no snapshot was taken.";

/// What a snapshot is for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Wanted {
    /// The picture itself, not only its size.
    pub(super) pixels: bool,
    /// The picture at its full size too.
    pub(super) full: bool,
}

/// What still runs, for the message when the time is over.
#[derive(Default)]
struct Stages(Mutex<StageLists>);

#[derive(Default)]
struct StageLists {
    running: Vec<Stage>,
    /// Those whose own time was over: they do not run any more but are the cause.
    late: Vec<Stage>,
}

struct Running<'a>(&'a Stages, Stage);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut lists = self.0.lists();
        if let Some(at) = lists.running.iter().position(|stage| *stage == self.1) {
            lists.running.remove(at);
        }
    }
}

impl Stages {
    fn lists(&self) -> std::sync::MutexGuard<'_, StageLists> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn track<T>(
        &self,
        stage: Stage,
        work: impl Future<Output = Result<T, OperationError>>,
    ) -> Result<T, OperationError> {
        self.lists().running.push(stage);
        let running = Running(self, stage);
        let result = work.await;
        drop(running);
        let mut lists = self.lists();
        match &result {
            Ok(_) => lists.late.retain(|late| *late != stage),
            Err(OperationError::Timeout { .. }) if !lists.late.contains(&stage) => {
                lists.late.push(stage);
            }
            Err(_) => {}
        }
        result
    }

    fn timed_out(&self) -> OperationError {
        let lists = self.lists();
        let mut stages = lists.late.clone();
        for stage in &lists.running {
            if !stages.contains(stage) {
                stages.push(*stage);
            }
        }
        OperationError::Timeout {
            message: format!(
                "Snapshot capture timed out after {}ms. Try the snapshot again.",
                TIMEOUT.as_millis()
            ),
            timeout_ms: u64::try_from(TIMEOUT.as_millis()).ok(),
            reason: None,
            stages: Some(stages),
        }
    }
}

fn page_changed() -> OperationError {
    OperationError::failed("The page changed while capturing its snapshot. Take another snapshot.")
}

/// No moving pictures while it lives: they would slow the snapshot down and be slowed down by it.
struct Held(Arc<Tab>);

impl Held {
    fn new(tab: &Arc<Tab>) -> Self {
        let (viewers, recording) = {
            let mut state = tab.state();
            state.captures += 1;
            (state.viewers.clone(), state.recording.clone())
        };
        for viewer in viewers {
            viewer.hold();
        }
        if let Some(recording) = recording {
            recording.hold();
        }
        Self(Arc::clone(tab))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let (viewers, recording) = {
            let mut state = self.0.state();
            state.captures = state.captures.saturating_sub(1);
            if state.captures > 0 {
                return;
            }
            (state.viewers.clone(), state.recording.clone())
        };
        for viewer in viewers {
            viewer.go_on();
        }
        if let Some(recording) = recording {
            recording.go_on();
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageState {
    url: String,
    title: String,
    loading: bool,
    visible_text: String,
}

struct Picture {
    data: String,
    size: Size,
    full: Option<(String, Size)>,
}

/// Hidden values of one frame, or nothing when it did not answer.
type Read = (FrameKey, Option<Vec<String>>);

async fn read_hidden(tab: &Tab, frames: &[FrameKey]) -> Result<Vec<Read>, OperationError> {
    if tab.page.frames() != frames {
        return Err(page_changed());
    }
    let read = frames.iter().map(|frame| async move {
        let values = async {
            let world = tab.page.world(*frame, World::Own).await?;
            world.evaluate::<Vec<String>>(MASKED).await
        };
        let values = tokio::time::timeout(FRAME_TIMEOUT, values).await;
        (*frame, values.ok().and_then(Result::ok))
    });
    let read = join_all(read).await;
    if read
        .iter()
        .any(|(frame, values)| *frame == MAIN && values.is_none())
    {
        return Err(page_changed());
    }
    Ok(read)
}

async fn take_picture(tab: &Tab, wanted: Wanted, scale: f64) -> Result<Picture, OperationError> {
    let unreadable = || OperationError::failed("The snapshot could not read its screenshot.");
    let page = &tab.page;
    if !wanted.pixels {
        // A real picture tells the size exactly, and a rough one is cheap.
        let format = Format::Jpeg(10);
        let data = capture_encoded(page.session(), format, PICTURE_TIMEOUT).await?;
        let size = encoded_size(&data, format).ok_or_else(unreadable)?;
        return Ok(Picture {
            data: String::new(),
            size: if scale < 1.0 {
                size.scaled(scale)
            } else {
                size
            },
            full: None,
        });
    }
    let data = capture_encoded(page.session(), Format::Png, PICTURE_TIMEOUT).await?;
    let size = encoded_size(&data, Format::Png).ok_or_else(unreadable)?;
    if scale >= 1.0 {
        return Ok(Picture {
            data,
            size,
            full: None,
        });
    }
    let smaller = size.scaled(scale);
    let shrunk = shrink(page, &data, Format::Png, smaller).await?;
    let shrunk_size = encoded_size(&shrunk, Format::Png).ok_or_else(unreadable)?;
    Ok(Picture {
        data: shrunk,
        size: shrunk_size,
        full: wanted.full.then_some((data, size)),
    })
}

/// A frame that did not say what it hides must not be in the tree.
async fn check_unread(tab: &Tab, tree: &str, unread: &[FrameKey]) -> Result<(), OperationError> {
    #[allow(clippy::unwrap_used)]
    static FILLED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^\s*- iframe (?:\[active\] )?\[ref=(\S+?)\].*:$").unwrap()
    });
    if unread.is_empty() {
        return Ok(());
    }
    for found in FILLED.captures_iter(tree) {
        let Some(name) = found.get(1) else { continue };
        let progress = Progress::new("locator.elementHandle", Duration::from_secs(2));
        let frame = progress
            .run(async {
                let selector = tab
                    .page
                    .selector(&format!("aria-ref={}", name.as_str()))
                    .await?;
                let iframe = tab.page.attached(&selector, &progress).await?;
                tab.page.content_frame(&iframe).await
            })
            .await?;
        if frame.is_some_and(|frame| unread.contains(&frame)) {
            let timeout = FRAME_TIMEOUT.as_millis();
            return Err(OperationError::Timeout {
                message: format!(
                    "A frame on the page didn't answer within {timeout}ms, so its content couldn't be checked for hidden values. Try the snapshot again."
                ),
                timeout_ms: u64::try_from(timeout).ok(),
                reason: None,
                stages: Some(vec![Stage::Frames]),
            });
        }
    }
    Ok(())
}

struct Captured {
    state: PageState,
    tree: String,
    picture: Picture,
}

async fn capture(
    service: &Service,
    tab: &Tab,
    wanted: Wanted,
    deadline: Instant,
    stages: &Stages,
) -> Result<Captured, OperationError> {
    #[allow(clippy::unwrap_used)]
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[ref=((?:f[0-9]+)?e[0-9]+)\]").unwrap());
    let page = &tab.page;
    let scale = (MAX_WIDTH / (f64::from(page.viewport().width) * RENDER_SCALE)).min(1.0);
    tab.void_refs();
    let stamp = tab.state().refs.stamp;
    let frames = page.frames();
    let before = stages
        .track(Stage::Frames, read_hidden(tab, &frames))
        .await?;
    let state = stages.track(Stage::PageState, async {
        let world = page.world(MAIN, World::Own).await?;
        Ok(world.evaluate::<PageState>(STATE).await?)
    });
    let picture = stages.track(Stage::Screenshot, take_picture(tab, wanted, scale));
    let tree = async {
        let tree = stages
            .track(Stage::AccessibilityTree, async {
                // A frame that never loads holds the tree until then.
                let left = deadline.saturating_duration_since(Instant::now() + AFTER_TREE);
                let progress =
                    Progress::new("page.ariaSnapshot", left.max(Duration::from_millis(1)));
                Ok(progress.run(page.aria_snapshot(&progress)).await?)
            })
            .await?;
        let after = stages
            .track(Stage::Frames, read_hidden(tab, &frames))
            .await?;
        Ok::<_, OperationError>((tree, after))
    };
    let (state, picture, (tree, after)) = tokio::try_join!(state, picture, tree)?;
    // A value that changed meanwhile may be in the tree under neither reading.
    let moved = before
        .iter()
        .zip(&after)
        .any(|((_, before), (_, after))| after.is_some() && before.is_some() && before != after);
    if moved {
        return Err(page_changed());
    }
    let known = after
        .iter()
        .zip(&before)
        .map(|((frame, after), (_, before))| {
            // One reading alone cannot say that nothing changed.
            (*frame, before.as_ref().and(after.as_ref()))
        });
    let unread: Vec<FrameKey> = known
        .clone()
        .filter(|(_, values)| values.is_none())
        .map(|(frame, _)| frame)
        .collect();
    stages
        .track(Stage::Frames, check_unread(tab, &tree, &unread))
        .await?;
    let hidden = known
        .filter_map(|(_, values)| values)
        .flatten()
        .map(String::as_str);
    let hidden = Dotted::new(hidden).map_err(|_| OperationError::failed(TOO_LONG))?;
    // Addresses first, so that what is cut or hidden cannot leave a part of their content.
    let tree = tree_without_data(&tree);
    let tree = match &hidden {
        Some(hidden) => hidden.mask_tree(&tree),
        None => tree,
    };
    let tree = text::prefix(&tree, TEXT_LIMIT);
    // Hidden before it is cut, so that no part of a value is left at the end.
    let visible = match &hidden {
        Some(hidden) => hidden.mask(&state.visible_text),
        None => state.visible_text,
    };
    let generation = service.refs.next();
    let tree = {
        let mut state = tab.state();
        if state.refs.stamp != stamp {
            return Err(page_changed());
        }
        let names = &mut state.refs.names;
        NAME.replace_all(tree, |found: &regex::Captures<'_>| {
            let native = found.get(1).map_or("", |native| native.as_str());
            let name = format!("{generation}-{native}");
            names.insert(name.clone(), native.to_owned());
            format!("[ref={name}]")
        })
        .into_owned()
    };
    Ok(Captured {
        state: PageState {
            url: text::without_data(&state.url).into_owned(),
            visible_text: text::prefix(&visible, TEXT_LIMIT).to_owned(),
            ..state
        },
        tree,
        picture,
    })
}

async fn retried(
    service: &Service,
    tab: &Tab,
    wanted: Wanted,
    deadline: Instant,
    stages: &Stages,
) -> Result<Captured, OperationError> {
    let turn = {
        let mut state = tab.state();
        state.snapshots += 1;
        state.snapshots
    };
    match capture(service, tab, wanted, deadline, stages).await {
        // Not once a later snapshot named the elements: another try would void its names.
        Err(error)
            if Instant::now() < deadline
                && tab.state().snapshots == turn
                && error.to_string() != TOO_LONG =>
        {
            capture(service, tab, wanted, deadline, stages).await
        }
        captured => captured,
    }
}

fn whole(length: u32) -> i64 {
    i64::from(length)
}

pub(super) async fn take(
    service: &Service,
    tab: &Arc<Tab>,
    wanted: Wanted,
) -> Result<Value, OperationError> {
    let _turn = tab.capture.lock().await;
    if tab.state().closing {
        return Err(OperationError::failed("The preview tab closed."));
    }
    let held = Held::new(tab);
    let deadline = Instant::now() + TIMEOUT;
    let stages = Stages::default();
    let captured = {
        let work = std::pin::pin!(retried(service, tab, wanted, deadline, &stages));
        tokio::select! {
            biased;
            captured = work => match captured {
                // One of a step inside, which says nothing about the snapshot.
                Err(OperationError::Timeout { stages: None, .. }) => Err(stages.timed_out()),
                captured => captured,
            },
            () = tokio::time::sleep_until(deadline) => Err(stages.timed_out()),
        }
    }?;
    drop(held);
    let load_error = tab.load_error();
    let Captured {
        state,
        tree,
        picture,
    } = captured;
    let (console_entries, network_entries, action_timeline) = {
        let state = tab.state();
        (
            state
                .console
                .iter()
                .map(|line| line.entry.clone())
                .collect(),
            state.network.iter().cloned().collect(),
            state.actions.iter().cloned().collect(),
        )
    };
    let url = load_error
        .as_ref()
        .map_or(state.url, |error| error.url.clone());
    let accessibility_tree = Value::String(tree);
    let (width, height) = (whole(picture.size.width), whole(picture.size.height));
    let value = if wanted.pixels {
        serde_json::to_value(PreviewAutomationSnapshot {
            url,
            title: state.title,
            loading: state.loading,
            load_error,
            visible_text: state.visible_text,
            accessibility_tree,
            console_entries,
            network_entries,
            action_timeline,
            screenshot: PreviewAutomationSnapshotScreenshot {
                mime_type: lit::ImagePng,
                data: picture.data,
                width,
                height,
            },
            full_screenshot: picture.full.map(|(data, size)| {
                PreviewAutomationSnapshotFullScreenshot {
                    data,
                    width: whole(size.width),
                    height: whole(size.height),
                }
            }),
        })
    } else {
        serde_json::to_value(PreviewAutomationSnapshotMetadata {
            url,
            title: state.title,
            loading: state.loading,
            load_error,
            visible_text: state.visible_text,
            accessibility_tree,
            console_entries,
            network_entries,
            action_timeline,
            screenshot: PreviewAutomationSnapshotMetadataScreenshot { width, height },
            full_screenshot: None,
        })
    };
    value.map_err(|error| OperationError::failed(error.to_string()))
}
