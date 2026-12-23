//! Types of `packages/contracts/src/previewCapture.ts`.

use serde::{Serialize, Deserialize};
#[allow(unused_imports)]
use crate::*;
use crate::lit;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewCaptureFailure {
#[serde(rename = "_tag")]
pub tag: lit::PreviewCaptureFailure,
pub reason: PreviewCaptureFailureReason,
pub stage: PreviewCaptureFailureStage,
}

string_enum! {
pub enum PreviewCaptureFailureReason {
RendererUnavailable = "renderer-unavailable",
CaptureUnavailable = "capture-unavailable",
CaptureTimeout = "capture-timeout",
RecordingConflict = "recording-conflict",
CaptureFailed = "capture-failed",
}
}

string_enum! {
pub enum PreviewCaptureFailureStage {
Screenshot = "screenshot",
CapturePage = "capture-page",
RecordingStart = "recording-start",
}
}

