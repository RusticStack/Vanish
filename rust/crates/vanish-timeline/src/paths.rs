//! Workspace-relative display paths and previewable images
//! (`filePathDisplay`, `shared/path`, `shared/mediaPreview`).

use crate::re::Matches as _;

re!(POSITION, r":([0-9]+)(?::([0-9]+)|-([0-9]+))?$");
re!(DRIVE, r"^[a-zA-Z]:(?:[/\\]|$)");
re!(SLASH_DRIVE, r"^/[a-zA-Z]:(?:[/\\]|$)");
re!(SCHEME, r"(?i)^([a-z][a-z0-9+.-]+)://");

fn is_windows_absolute(path: &str) -> bool {
    path.starts_with("\\\\") || DRIVE.hits(path)
}

pub(crate) fn is_host_path(path: &str) -> bool {
    path.starts_with('/')
        || is_windows_absolute(path)
        || path.starts_with("~/")
        || path.starts_with("~\\")
}

fn strip_slash_drive(path: &str) -> &str {
    if SLASH_DRIVE.hits(path) {
        &path[1..]
    } else {
        path
    }
}

/// The path as a row names it: under the workspace folder's name when inside
/// the workspace, with a `:line[:column]` suffix kept.
pub(crate) fn workspace_relative(with_position: &str, root: Option<&str>) -> String {
    let mut path = with_position;
    let mut position = String::new();
    if let Some(found) = POSITION.as_ref().and_then(|r| r.captures(with_position))
        && let Some(whole) = found.get(0)
    {
        path = &with_position[..whole.start()];
        let number = |i: usize| {
            found
                .get(i)
                .and_then(|m| m.as_str().parse::<u64>().ok())
                .filter(|n| *n > 0)
        };
        if let Some(line) = number(1) {
            position = format!(":{line}");
            if let Some(column) = number(2) {
                position.push_str(&format!(":{column}"));
            }
        }
    }
    let root = root.filter(|r| !r.is_empty());
    let windows =
        root.is_none_or(|r| is_windows_absolute(strip_slash_drive(r)) || r.starts_with("//"));
    let normalize = |p: &str| {
        if windows {
            strip_slash_drive(&p.replace('\\', "/")).to_owned()
        } else {
            p.to_owned()
        }
    };
    let path = normalize(path);
    let mut shown = path.clone();
    if let Some(root) = root {
        let root = normalize(root);
        let root = root.trim_end_matches('/');
        let label = root.rsplit('/').next().unwrap_or_default();
        let lower = |s: &str| {
            if windows {
                s.to_lowercase()
            } else {
                s.to_owned()
            }
        };
        let compared = lower(&path);
        let root_compared = lower(root);
        if compared == root_compared {
            label.clone_into(&mut shown);
        } else if compared.starts_with(&format!("{root_compared}/")) {
            let suffix = path.get(root.len() + 1..).unwrap_or_default();
            shown = format!("{label}/{suffix}");
        } else if !is_host_path(&path) {
            let relative = path
                .strip_prefix('.')
                .filter(|rest| rest.starts_with('/'))
                .unwrap_or(&path)
                .trim_start_matches('/');
            if !compared.starts_with(&format!("{}/", lower(label))) {
                shown = format!("{label}/{relative}");
            }
        }
    }
    shown.push_str(&position);
    shown
}

const IMAGE_EXTENSIONS: [&str; 15] = [
    ".apng", ".avif", ".bmp", ".gif", ".ico", ".heic", ".heif", ".jfif", ".jpeg", ".jpg", ".png",
    ".svg", ".tif", ".tiff", ".webp",
];

/// The trimmed path of an image a tool viewed, when a client can load it.
pub(crate) fn image_preview(path: &str) -> Option<&str> {
    let path = path.trim();
    if path.len() > 4096 && path.encode_utf16().count() > 4096 {
        return None;
    }
    if path.contains(['\r', '\n']) {
        return None;
    }
    let remote = SCHEME
        .as_ref()
        .and_then(|r| r.captures(path))
        .and_then(|c| c.get(1))
        .is_some_and(|scheme| !scheme.as_str().to_ascii_lowercase().starts_with("file"));
    if remote {
        return None;
    }
    let lower = path.to_lowercase();
    IMAGE_EXTENSIONS
        .iter()
        .any(|extension| lower.ends_with(extension))
        .then_some(path)
}
