//! What a viewer takes along from a page: a picture of what it shows, or a video.

use std::sync::Arc;
use std::time::Duration;

use vanish_preview_wire::stream::FromServer;

use super::picture::{Format, capture_encoded};
use super::{Viewer, lock};
use crate::error::OperationError;
use crate::recording::{Recorder, Recording};
use crate::tabs::Tab;

const PICTURE_TIMEOUT: Duration = Duration::from_secs(5);
/// In base64. A message of a chat takes no picture that is much larger.
const MOST_PNG: usize = 8 * 1024 * 1024 / 3 * 4;
const QUALITY: u32 = 90;

impl Viewer {
    /// Works on one wish at a time; another one meanwhile is a second press of the same button.
    pub(super) async fn keep(&self, tab: &Arc<Tab>, wish: Wish) {
        if std::mem::replace(&mut lock(&self.hands).keeping, true) {
            return;
        }
        let kept = match wish {
            Wish::Picture => self.shoot(tab).await,
            Wish::Record(on) => {
                let kept = self.record(tab, on).await;
                tab.tell_recording();
                kept
            }
        };
        lock(&self.hands).keeping = false;
        match kept {
            Ok(Some(message)) => self.push(message),
            Ok(None) => {}
            Err(error) => self.push(FromServer::Failed {
                message: error.to_string(),
            }),
        }
    }

    async fn shoot(&self, tab: &Tab) -> Result<Option<FromServer>, OperationError> {
        let _needed = tab.painting.need();
        let _turn = tab.capture.lock().await;
        let mut picture = capture_encoded(&self.session, Format::Png, PICTURE_TIMEOUT).await?;
        if picture.len() > MOST_PNG {
            let smaller = Format::Jpeg(QUALITY);
            picture = capture_encoded(&self.session, smaller, PICTURE_TIMEOUT).await?;
        }
        Ok(Some(FromServer::Shot { picture }))
    }

    async fn record(&self, tab: &Arc<Tab>, on: bool) -> Result<Option<FromServer>, OperationError> {
        let Some(service) = tab.service.upgrade() else {
            return Ok(None);
        };
        if on {
            Recording::start(&service, tab, Recorder::User).await?;
            return Ok(None);
        }
        let unsaved = |error: std::io::Error| {
            OperationError::failed(format!("The recording could not be saved: {error}"))
        };
        let folder = tab.own_folder(&service).await.map_err(unsaved)?;
        let video = Recording::stop(tab, Recorder::User, &folder, "recording").await?;
        Ok(Some(tab.keep_recording(video).await))
    }
}

pub(super) enum Wish {
    Picture,
    /// Begins a video, or ends it and has it.
    Record(bool),
}
