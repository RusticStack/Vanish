//! The browser that agents and the user share: one headless Chromium driven by the server.

mod agent;
pub mod browser;
pub mod browsers;
pub mod cdp;
mod control;
mod error;
pub mod host;
pub mod identity;
pub mod install;
pub mod launch;
pub mod manager;
pub mod page;
mod preview;
mod profiles;
mod proxy;
mod recording;
pub mod setup;
mod shot;
#[cfg(windows)]
mod sys;
mod tabs;
mod text;
mod time;
mod tools;
mod viewer;

pub use agent::{Operation, Request};
pub use error::OperationError;
pub use preview::{Preview, PreviewOptions, ProfileReporter, Upload, UploadError};
pub use recording::MAX_BYTES as MAX_RECORDING_BYTES;
pub use shot::{PageMessage, PagePicture, PageShot, PictureError};
pub use tools::{ToolAnswer, ToolCaller, ToolContent};
