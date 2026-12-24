//! Opening and revealing paths in the file manager.

use vanish_contracts::ExternalLauncherBrowserSpawnError;

use super::args::{may_exist, without_position};

#[cfg(not(windows))]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
use linux as platform;
#[cfg(windows)]
use windows as platform;

pub(super) use platform::{Action, display_of, open_url, opener, perform, plan, session_display};

/// Without a position from the client, `a.js:12` is the file `a.js` unless that literal name exists.
fn literal_target(target: &str, has_position: bool) -> String {
    if has_position || may_exist(target) {
        return target.to_owned();
    }
    without_position(target).unwrap_or_else(|| target.to_owned())
}

fn is_web_address(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

fn browser_error(
    url: &str,
    program: &crate::launch::Launch,
    cause: &dyn std::fmt::Display,
) -> ExternalLauncherBrowserSpawnError {
    ExternalLauncherBrowserSpawnError {
        tag: Default::default(),
        command: program.program.to_string_lossy().into_owned(),
        args: program.args.clone(),
        cause: serde_json::Value::String(cause.to_string()),
        target: url.to_owned(),
    }
}
