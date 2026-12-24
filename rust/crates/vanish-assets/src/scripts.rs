//! The scripts put into pages an agent wrote. They talk to the app's frame around the page; the
//! message names are those today's clients listen for.

use std::sync::LazyLock;

use regex::Regex;

/// Present on the address of an HTML page shown over the whole window.
pub(crate) const FULLSCREEN_PARAM: &str = "vanish-fullscreen";

/// Hands Escape to the app, so that a page over the whole window can be closed.
pub(crate) const ESCAPE: &str = concat!("<script>", include_str!("scripts/escape.js"), "</script>");

/// Keeps the scroll position of a file preview when it reloads.
pub(crate) const PREVIEW_SCROLL: &str = concat!(
    "<script>",
    include_str!("scripts/file_preview_scroll.js"),
    "</script>"
);

const MCP_THEME: &str = concat!(
    "<script>\n",
    include_str!("scripts/mcp_app_theme.js"),
    "\n</script>"
);
const MCP_COOKIE: &str = concat!(
    "<script>",
    include_str!("scripts/mcp_app_cookie.js"),
    "</script>"
);
const MCP_DOCUMENT: &str = concat!(
    "<script>",
    include_str!("scripts/mcp_app_document.js"),
    "</script>"
);

fn pattern(source: &str) -> Option<Regex> {
    Regex::new(source).ok()
}

static THEME_PREFIX: LazyLock<Option<Regex>> = LazyLock::new(|| {
    pattern(r#"(?i)^\s*<!doctype[^>]*>\s*(?:<meta\s+http-equiv="Content-Security-Policy"[^>]*>)?"#)
});
static COOKIE_PREFIX: LazyLock<Option<Regex>> = LazyLock::new(|| {
    pattern(
        r#"(?i)^(?:\s*<!doctype[^>]*>\s*)?(?:<meta http-equiv="Content-Security-Policy" content="[^"]*">)?"#,
    )
});
static DOCUMENT_PREFIX: LazyLock<Option<Regex>> = LazyLock::new(|| {
    pattern(
        r#"(?i)^(?:\s*<!doctype\s+html\s*>\s*)?(?:<meta http-equiv="Content-Security-Policy" content="[^"]*">)?"#,
    )
});

/// Puts `script` behind the doctype and the policy captured with the page, which must come before
/// anything that runs. Without either, `otherwise` comes first.
fn insert(html: &str, prefix: Option<&Regex>, otherwise: &str, script: &str) -> String {
    let at = prefix
        .and_then(|prefix| prefix.find(html))
        .map_or(0, |found| found.end());
    let (before, after) = html.split_at(at);
    let before = if at == 0 { otherwise } else { before };
    format!("{before}{script}{after}")
}

/// An MCP app's page. `document` binds the app's frame to this page, by the proof made with its
/// address; the proof is only ever put into a page that is opened, not one that is fetched.
pub(crate) fn mcp_app(html: &str, document: bool, proof: Option<&str>) -> String {
    let html = html.strip_prefix('\u{feff}').unwrap_or(html);
    let html = insert(html, THEME_PREFIX.as_ref(), "<!doctype html>", MCP_THEME);
    let html = insert(&html, COOKIE_PREFIX.as_ref(), "", MCP_COOKIE);
    if !document {
        return html;
    }
    let proof = serde_json::Value::from(proof)
        .to_string()
        .replace('<', "\\u003c");
    let script = MCP_DOCUMENT.replace("__PROOF__", &proof);
    insert(&html, DOCUMENT_PREFIX.as_ref(), "<!doctype html>", &script)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apps_policy_stays_before_every_script() {
        let policy = r#"<meta http-equiv="Content-Security-Policy" content="default-src 'none'">"#;
        let page = mcp_app(
            &format!("\u{feff}<!DOCTYPE html>{policy}<p>app</p>"),
            true,
            Some("a<b"),
        );
        assert!(page.starts_with(&format!("<!DOCTYPE html>{policy}<script>")));
        assert_eq!(page.matches("<script>").count(), 3);
        assert!(page.ends_with("<p>app</p>"));
        assert!(page.contains(r#"proof:"a\u003cb""#));

        let bare = mcp_app("<p>app</p>", true, None);
        assert!(bare.starts_with("<!doctype html><script>"));
        assert!(bare.contains("proof:null"));
        assert!(!mcp_app("<p>app</p>", false, Some("secret")).contains("secret"));
    }
}
