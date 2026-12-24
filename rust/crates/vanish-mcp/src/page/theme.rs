//! The look of Vanish in a page, placed where the page's own rules come after it.

use std::sync::LazyLock;

use regex::Regex;

use super::tags::{ATTRIBUTE, pattern, tags};

/// The colors of `app/theme.json`. `--accent` is the color of the brand here, as in every page
/// written so far; the app's `accent` is `--accent-surface`.
const COLORS: &str = concat!(
    ":root{color-scheme:dark;",
    "--background:#000000;--foreground:#f5f5f5;",
    "--muted:#ffffff08;--muted-foreground:#a1a1a1;",
    "--card:#111111;--card-foreground:#f5f5f5;",
    "--popover:#111111;--popover-foreground:#f5f5f5;",
    "--secondary:#ffffff08;--secondary-foreground:#f5f5f5;",
    "--border:#ffffff14;--input:#ffffff1c;--ring:oklch(0.571 0.21 264);",
    "--primary:oklch(0.571 0.21 264);--primary-foreground:#ffffff;",
    "--accent:oklch(0.571 0.21 264);--accent-foreground:#ffffff;",
    "--accent-surface:#ffffff0a;--accent-surface-foreground:#f5f5f5;",
    "--destructive:#fb414a;--destructive-foreground:#ff6467;--destructive-surface:#fb414a29;",
    "--warning:#fe9a00;--warning-foreground:#ffb900;--warning-surface:#fe9a0029;",
    "--success:#00bc7d;--success-foreground:#00d492;",
    "--info:#2b7fff;--info-foreground:#51a2ff;",
    "--code-background:#0f0f0f;--code-foreground:#f5f5f5;",
    "--chart-1:#2b7fff;--chart-2:#00bc7d;--chart-3:#fe9a00;",
    "--chart-4:#ad46ff;--chart-5:#ff2056;--chart-6:#a3e635;",
    "--radius:8px;",
    "--font-sans:Inter,\"Segoe UI\",system-ui,-apple-system,sans-serif;",
    "--font-mono:Consolas,\"Cascadia Mono\",\"DejaVu Sans Mono\",Menlo,monospace}",
);
/// The gutter keeps rings and shadows at the edge of the picture whole.
const BASE: &str = concat!(
    "html{box-sizing:border-box;padding:8px;color:var(--foreground);",
    "font-family:var(--font-sans);font-size:14px;line-height:1.5;",
    "-webkit-font-smoothing:antialiased;-webkit-text-size-adjust:100%}",
    "body{margin:0}",
    "code,kbd,pre,samp{font-family:var(--font-mono)}",
);
const BACKGROUND: &str = "html{background:var(--background)}";
const VIEWPORT: &str =
    r#"<meta name="viewport" content="width=device-width, initial-scale=1">"#;

static DOCTYPE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)^\s*<!doctype[^>]*>"));
static PAGE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^\s*<(?:!doctype\s+html|html)[\s>]"));

pub(super) fn starts_like_a_page(text: &str) -> bool {
    PAGE.is_match(text)
}

fn names_viewport(tag: &str) -> bool {
    ATTRIBUTE.captures_iter(tag).any(|attribute| {
        let part = |at| attribute.get(at).map_or("", |part| part.as_str());
        part(1).eq_ignore_ascii_case("name")
            && part(2)
                .trim_matches(['"', '\''])
                .eq_ignore_ascii_case("viewport")
    })
}

/// Where what Vanish adds goes into a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Entry {
    pub at: usize,
    /// The page has a `<head>` to put it in.
    head: bool,
    doctype: bool,
    viewport: bool,
}

impl Entry {
    pub fn of(html: &str) -> Self {
        let doctype = DOCTYPE.find(html).map(|found| found.end());
        let mut entry = Self {
            at: doctype.unwrap_or(0),
            head: false,
            doctype: doctype.is_some(),
            viewport: false,
        };
        let mut templates = 0_usize;
        for tag in tags(html) {
            match (tag.name.as_str(), tag.closing) {
                ("template", false) => templates += 1,
                ("template", true) => templates = templates.saturating_sub(1),
                _ if templates > 0 || tag.closing => {}
                ("html", _) if !entry.head => {
                    entry.at = tag.at.end;
                    entry.doctype = true;
                }
                ("head", _) if !entry.head => {
                    entry.at = tag.at.end;
                    entry.head = true;
                }
                ("meta", _) => {
                    let source = html.get(tag.at).unwrap_or_default();
                    entry.viewport |= names_viewport(source);
                }
                ("body", _) => break,
                _ => {}
            }
        }
        entry
    }

    /// The page with the look of Vanish; its own background only where it stands alone.
    pub fn dress(&self, html: &str, alone: bool) -> String {
        let (before, after) = html.split_at_checked(self.at).unwrap_or(("", html));
        let viewport = if self.viewport { "" } else { VIEWPORT };
        let background = if alone { BACKGROUND } else { "" };
        let (open, close) = match (self.head, self.doctype) {
            (true, _) => ("", ""),
            (false, true) => ("<head>", "</head>"),
            (false, false) => ("<!doctype html><head>", "</head>"),
        };
        format!(
            "{before}{open}{viewport}<style>{COLORS}{BASE}{background}</style>{close}{after}"
        )
    }
}
