//! The browser that agents and the user share: one headless Chromium driven by the server.

pub mod browser;
pub mod browsers;
pub mod cdp;
mod control;
pub mod host;
pub mod identity;
pub mod install;
pub mod launch;
pub mod manager;
pub mod page;
#[cfg(windows)]
mod sys;
mod time;
