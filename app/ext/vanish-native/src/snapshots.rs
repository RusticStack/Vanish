//! A picture of a window of another program, taken when the user asks for one and only then. It is
//! handed to TSX, which puts it into the message, and kept nowhere else.

#[cfg(target_os = "linux")]
#[path = "snapshots/portal.rs"]
mod device;
#[cfg(windows)]
#[path = "snapshots/window.rs"]
mod device;

use nsh_core::prelude::*;
use tokio::sync::oneshot;

use crate::live;

/// How this computer lets an app capture windows.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum SnapShotWay {
    /// The app finds the window itself.
    Window,
    /// The desktop asks what to capture.
    Desktop,
    None,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct SnapShotWindow {
    pub id: u32,
    pub app: String,
    pub title: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct SnapShot {
    /// A PNG.
    pub bytes: Vec<u8>,
    /// None when the desktop does not say what it captured.
    pub window: Option<SnapShotWindow>,
}

#[cfg(not(any(windows, target_os = "linux")))]
mod device {
    use super::{SnapShot, SnapShotWay, SnapShotWindow};

    pub fn way() -> SnapShotWay {
        SnapShotWay::None
    }

    pub fn windows() -> Result<Vec<SnapShotWindow>, String> {
        Ok(Vec::new())
    }

    pub fn take(_: Option<u32>) -> Result<Option<SnapShot>, String> {
        Ok(None)
    }
}

/// Asks the system on a thread of its own: it may take a while, and on Linux the user answers first.
async fn aside<T: Send + 'static>(ask: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let (tell, answer) = oneshot::channel();
    std::thread::Builder::new()
        .name("snapshot".to_owned())
        .spawn(move || {
            // Nobody waits any more when the app is closing.
            let _ = tell.send(ask());
        })
        .map_err(|error| format!("The computer has no room for it: {error}"))?;
    let answer = live::keep_running(answer).await;
    answer.map_err(|_| "The window could not be captured.".to_owned())
}

/// Pictures of other programs' windows.
#[module]
pub struct SnapShots;

#[module]
impl SnapShots {
    /// Asks how this computer lets the app capture windows.
    pub async fn way() -> Result<SnapShotWay, String> {
        aside(device::way).await
    }

    /// The windows of other programs that can be captured, the one in front first.
    pub async fn windows() -> Result<Vec<SnapShotWindow>, String> {
        aside(device::windows).await?
    }

    /// Captures a window, without an id the one in front. Null when that is none of another
    /// program, and when the user called it off.
    pub async fn take(id: Option<u32>) -> Result<Option<SnapShot>, String> {
        aside(move || device::take(id)).await?
    }
}
