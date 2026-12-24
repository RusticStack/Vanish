//! The pixel sizes of the images a finished reply embeds and of the one a tool opened, so that a
//! client keeps their place free before it has loaded them.

use std::sync::LazyLock;
use std::time::Duration;

use pulldown_cmark::{Event, Options, Parser, Tag};
use regex::Regex;
use vanish_contracts::{
    AssetImageDimensions, OrchestrationV2LatestVisibleMessageSummaryRole as Role,
    OrchestrationV2MessageMediaSizes as Sizes, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus,
};
use vanish_workspace::assets::image_size;
use vanish_workspace::paths;

use crate::decide::citations::percent_decode;
use crate::model::Update;

/// A client measures the images after these itself.
const MAX_IMAGES: usize = 32;
/// A network drive that does not answer must not hold up the run.
const DEADLINE: Duration = Duration::from_secs(2);

/// Adds the sizes to an update that shows local images for the first time. `folder` is what their
/// relative paths start from.
pub(super) async fn measure(update: &mut Update, folder: impl FnOnce() -> Option<String>) {
    match update {
        Update::MessageUpdated { message, .. }
            if message.role == Role::Assistant
                && !message.streaming
                && message.media_sizes.is_none()
                && may_embed(&message.text) =>
        {
            let (text, folder) = (message.text.clone(), folder());
            message.media_sizes = off_thread(move || embedded(&text, folder.as_deref())).await;
        }
        Update::TurnItemUpdated { turn_item, .. } => match turn_item.as_mut() {
            OrchestrationV2TurnItem::AssistantMessage(item)
                if !item.streaming && item.media_sizes.is_none() && may_embed(&item.text) =>
            {
                let (text, folder) = (item.text.clone(), folder());
                item.media_sizes = off_thread(move || embedded(&text, folder.as_deref())).await;
            }
            OrchestrationV2TurnItem::DynamicTool(item)
                if item.status == OrchestrationV2TurnItemStatus::Completed
                    && item.viewed_image_dimensions.is_none() =>
            {
                if let Some(path) = item.viewed_image_path.clone() {
                    let folder = folder();
                    item.viewed_image_dimensions =
                        off_thread(move || opened(&path, folder.as_deref())).await;
                }
            }
            _ => {}
        },
        _ => {}
    }
}

async fn off_thread<T: Send + 'static>(
    read: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    let read = tokio::task::spawn_blocking(read);
    tokio::time::timeout(DEADLINE, read).await.ok()?.ok()?
}

/// Most replies embed nothing; only the others are parsed.
fn may_embed(text: &str) -> bool {
    text.contains("![") || text.contains("<img") || text.contains("<IMG")
}

fn embedded(text: &str, folder: Option<&str>) -> Option<Sizes> {
    let mut sizes = Sizes::new();
    let mut seen = Vec::new();
    for destination in destinations(text) {
        let Some(named) = named(&destination) else {
            continue;
        };
        if seen.contains(&named) {
            continue;
        }
        if seen.len() == MAX_IMAGES {
            break;
        }
        if let Some(size) = size(&named, folder) {
            sizes.insert(named.clone(), size);
        }
        seen.push(named);
    }
    (!sizes.is_empty()).then_some(sizes)
}

/// A tool reports the path as it is on disk, not as a link would write it.
fn opened(path: &str, folder: Option<&str>) -> Option<AssetImageDimensions> {
    let is_url = path
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"));
    if is_url {
        size(&named(path)?, folder)
    } else {
        size(path, folder)
    }
}

fn size(named: &str, folder: Option<&str>) -> Option<AssetImageDimensions> {
    // Windows signs in to the host of a share as soon as anything opens a path on it.
    if paths::is_network_path(named) && !folder.is_some_and(|f| paths::is_within(f, named)) {
        return None;
    }
    let is_host_path = named.starts_with('/') || paths::is_windows_drive_path(named);
    let size = if is_host_path || paths::is_network_path(named) {
        image_size(named)
    } else {
        image_size(&paths::resolve(folder?, named))
    }?;
    Some(AssetImageDimensions {
        width: size.width.try_into().ok()?,
        height: size.height.try_into().ok()?,
    })
}

/// The path a destination names on this computer, which is also its key among the sizes
/// (`markdownImageSizeKey`). `None` for the web and for what is no path.
fn named(destination: &str) -> Option<String> {
    static ELSEWHERE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"^(?:[A-Za-z][A-Za-z0-9+.-]*:|~[/\\]|//|[#?])").ok());
    let source = destination.trim_matches([' ', '\t', '\r', '\n']);
    let source = source
        .strip_prefix('<')
        .and_then(|inner| inner.strip_suffix('>'))
        .unwrap_or(source);
    let decode = |path: &str| {
        let path = percent_decode(path, true).unwrap_or_else(|| path.to_owned());
        // `/C:/x` is how a URL writes a drive.
        match path.strip_prefix('/') {
            Some(drive) if paths::is_windows_drive_path(drive) => drive.to_owned(),
            _ => path,
        }
    };
    if let Ok(url) = url::Url::parse(source)
        && url.scheme() == "file"
    {
        return url.host_str().is_none().then(|| decode(url.path()));
    }
    if source.is_empty()
        || !paths::is_windows_drive_path(source)
            && ELSEWHERE.as_ref().is_none_or(|p| p.is_match(source))
    {
        return None;
    }
    let path = source.split(['#', '?']).next().unwrap_or_default();
    Some(decode(path)).filter(|path| !path.is_empty())
}

/// What the images of a reply point to, those written as HTML last.
fn destinations(text: &str) -> Vec<String> {
    static DRIVE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r#"\]\(\s*(?:<([A-Za-z]:\\[^<>\n]*)>|([A-Za-z]:\\[^\s"]*))[^)]*\)$"#).ok()
    });
    static SOURCE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r#"(?i)<img\b[^>]*?\ssrc\s*=\s*(?:"([^"]*)"|'([^']*)')"#).ok());
    let first = |pattern: &Option<Regex>, text: &str| -> Option<String> {
        let found = pattern.as_ref()?.captures(text)?;
        let group = found.get(1).or_else(|| found.get(2))?;
        Some(group.as_str().to_owned())
    };
    let mut found = Vec::new();
    let mut html = String::new();
    for (event, range) in Parser::new_ext(text, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                // Markdown takes the backslashes of a Windows path for escapes.
                let written = text.get(range).and_then(|raw| first(&DRIVE, raw));
                found.push(written.unwrap_or_else(|| dest_url.into_string()));
            }
            Event::Html(part) | Event::InlineHtml(part) => html.push_str(&part),
            _ => {}
        }
    }
    let tags = html.match_indices('<').map(|(at, _)| &html[at..]);
    found.extend(tags.filter_map(|tag| {
        let end = tag.find('>')?;
        Some(first(&SOURCE, &tag[..=end])?.replace("&amp;", "&"))
    }));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3 by 2 pixels.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x03\0\0\0\x02\x08\x02\0\0\0";

    fn folder_with(name: &str) -> (tempfile::TempDir, String) {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(name), PNG).unwrap();
        let path = folder.path().to_str().unwrap().to_owned();
        (folder, path)
    }

    #[test]
    fn embedded_images_are_keyed_by_the_path_they_name() {
        let (_folder, path) = folder_with("a shot.png");
        let text = format!(
            "![one](<a shot.png>) ![again](a%20shot.png)\n\n![full]({}/a%20shot.png)\n\n\
             ![web](https://example.com/x.png) ![gone](gone.png)\n\n\
             `![code](a%20shot.png)` <img width=\"9\" src=\"./a shot.png\">",
            path.replace('\\', "/")
        );
        let sizes = embedded(&text, Some(&path)).unwrap();
        let keys: Vec<&str> = sizes.keys().map(String::as_str).collect();
        let full = format!("{}/a shot.png", path.replace('\\', "/"));
        assert_eq!(keys, ["a shot.png", &full, "./a shot.png"]);
        assert!(
            sizes
                .values()
                .all(|size| (size.width, size.height) == (3, 2))
        );
        assert_eq!(embedded("![gone](gone.png)", Some(&path)), None);
    }

    #[test]
    fn the_image_a_tool_opened_is_named_literally() {
        let (_folder, path) = folder_with("shot 100%25#1.png");
        let size = opened("shot 100%25#1.png", Some(&path)).unwrap();
        assert_eq!((size.width, size.height), (3, 2));
    }

    #[test]
    fn a_share_of_another_computer_is_never_opened() {
        for share in ["\\\\host\\share\\x.png", "//host/share/x.png"] {
            assert_eq!(opened(share, Some("/work")), None);
            assert_eq!(named(&format!("file:{}", share.replace('\\', "/"))), None);
        }
    }

    #[test]
    fn a_windows_path_keeps_its_backslashes() {
        let text = r"![x](C:\work\.vanish\x.png) ![y](<C:\my work\_y.png>)";
        assert_eq!(
            destinations(text),
            [r"C:\work\.vanish\x.png", r"C:\my work\_y.png"]
        );
    }
}
