//! What shows a file, by the ending of its name.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Viewer {
    #[default]
    Text,
    Markdown,
    Table,
    Notebook,
    Html,
    Diagram,
    Image,
    Video,
    Audio,
    Archive,
    Database,
    Font,
    /// Nothing here shows it.
    Other,
}

const ENDINGS: &[(Viewer, &[&str])] = &[
    (Viewer::Markdown, &["md", "mdx", "markdown", "mdown", "mkd"]),
    (Viewer::Table, &["csv", "tsv"]),
    (Viewer::Notebook, &["ipynb"]),
    (Viewer::Html, &["html", "htm"]),
    (Viewer::Diagram, &["mmd", "mermaid"]),
    (
        Viewer::Image,
        &[
            "apng", "avif", "bmp", "gif", "ico", "jfif", "jpg", "jpeg", "png", "svg", "tif",
            "tiff", "webp",
        ],
    ),
    (
        Viewer::Video,
        &["mp4", "webm", "mov", "mkv", "avi", "m4v", "ogv"],
    ),
    (
        Viewer::Audio,
        &[
            "mp3", "wav", "ogg", "oga", "flac", "aac", "m4a", "opus", "aiff", "weba",
        ],
    ),
    (Viewer::Archive, &["zip", "jar", "tar", "gz", "tgz"]),
    (Viewer::Database, &["sqlite", "sqlite3", "db"]),
    (Viewer::Font, &["ttf", "otf", "woff", "woff2"]),
];

#[must_use]
pub fn of(path: &str) -> Viewer {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let Some((_, ending)) = name.rsplit_once('.') else {
        return Viewer::Text;
    };
    let ending = ending.to_lowercase();
    ENDINGS
        .iter()
        .find(|(_, endings)| endings.contains(&ending.as_str()))
        .map_or(Viewer::Text, |(viewer, _)| *viewer)
}

impl Viewer {
    /// The file is read as text, whatever draws it then.
    #[must_use]
    pub fn reads_text(self) -> bool {
        matches!(
            self,
            Self::Text | Self::Markdown | Self::Table | Self::Notebook | Self::Html | Self::Diagram
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ending_decides() {
        assert_eq!(of("docs/A.MD"), Viewer::Markdown);
        assert_eq!(of("C:\\a.png\\Makefile"), Viewer::Text);
        assert_eq!(of("a.tar.gz"), Viewer::Archive);
        assert_eq!(of(".env"), Viewer::Text);
    }
}
