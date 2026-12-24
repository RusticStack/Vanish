//! How the browser names itself: as Chrome, not as a headless one, which many sites turn away.

use serde_json::{Value, json};

use crate::launch::Version;

#[cfg(windows)]
const SYSTEM: &str = "Windows NT 10.0; Win64; x64";
#[cfg(not(windows))]
const SYSTEM: &str = "X11; Linux x86_64";

/// The user agent for the browser itself, which is all that a service worker ever sends. Chrome
/// froze it apart from the major version.
#[must_use]
pub fn user_agent(version: &str) -> Option<String> {
    let major = major(version)?;
    Some(format!(
        "Mozilla/5.0 ({SYSTEM}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36"
    ))
}

fn major(version: &str) -> Option<&str> {
    let major = version.split('.').next()?;
    (!major.is_empty() && major.bytes().all(|byte| byte.is_ascii_digit())).then_some(major)
}

/// Parameters of `Emulation.setUserAgentOverride`. The user agent and the client hints change
/// together: sites block a mismatch.
#[must_use]
pub fn chrome_identity(browser: &Version, release: &str) -> Option<Value> {
    let product = browser.product.strip_prefix("Headless");
    let version = product
        .unwrap_or(&browser.product)
        .strip_prefix("Chrome/")?;
    let major = major(version)?;
    let token = regex::Regex::new(r"HeadlessChrome/[\d.]+").ok()?;
    let named = format!("Chrome/{major}.0.0.0");
    let brands = |of_chrome: &str, of_other: &str| {
        json!([
            { "brand": "Chromium", "version": of_chrome },
            { "brand": "Google Chrome", "version": of_chrome },
            { "brand": "Not A(Brand", "version": of_other },
        ])
    };
    Some(json!({
        "userAgent": token.replace(&browser.user_agent, named.as_str()),
        "userAgentMetadata": {
            "brands": brands(major, "99"),
            "fullVersionList": brands(version, "99.0.0.0"),
            "platform": if cfg!(windows) { "Windows" } else { "Linux" },
            "platformVersion": if cfg!(windows) { "" } else { release },
            "architecture": if cfg!(target_arch = "aarch64") { "arm" } else { "x86" },
            "bitness": if cfg!(target_pointer_width = "64") { "64" } else { "32" },
            "model": "",
            "mobile": false,
            "wow64": false,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::{chrome_identity, user_agent};
    use crate::launch::Version;

    #[test]
    fn a_headless_browser_is_named_chrome_everywhere() {
        let version = Version {
            product: "HeadlessChrome/159.0.8154.112".to_owned(),
            user_agent: "Mozilla/5.0 HeadlessChrome/159.0.8154.112 Safari/537.36".to_owned(),
        };
        let identity = chrome_identity(&version, "6.1").unwrap_or_default();
        assert_eq!(
            identity["userAgent"],
            "Mozilla/5.0 Chrome/159.0.0.0 Safari/537.36"
        );
        let hints = &identity["userAgentMetadata"];
        assert_eq!(hints["brands"][1]["version"], "159");
        assert_eq!(hints["fullVersionList"][0]["version"], "159.0.8154.112");
        assert_eq!(hints["fullVersionList"][2]["version"], "99.0.0.0");
        assert!(
            user_agent("159.0.8154.112").is_some_and(|agent| agent.contains("Chrome/159.0.0.0 "))
        );
        assert_eq!(user_agent("x"), None);
    }
}
