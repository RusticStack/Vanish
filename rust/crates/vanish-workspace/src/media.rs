//! File types, told from the extension or the first bytes.

fn lower_extension(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let dot = name.rfind('.')?;
    Some(name[dot..].to_ascii_lowercase())
}

/// Lowercased extension with its dot, as `path.extname` gives it: none for `.npmrc`.
#[must_use]
pub fn extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rfind('.') {
        Some(dot) if dot > 0 && name != ".." => name[dot..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

const IMAGE_TYPES: &[(&str, &str)] = &[
    (".apng", "image/apng"),
    (".avif", "image/avif"),
    (".bmp", "image/bmp"),
    (".heic", "image/heic"),
    (".heif", "image/heif"),
    (".gif", "image/gif"),
    (".ico", "image/x-icon"),
    (".jfif", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".jpg", "image/jpeg"),
    (".png", "image/png"),
    (".svg", "image/svg+xml"),
    (".tif", "image/tiff"),
    (".tiff", "image/tiff"),
    (".webp", "image/webp"),
];
const VIDEO_TYPES: &[(&str, &str)] = &[
    (".avi", "video/x-msvideo"),
    (".m2t", "video/mp2t"),
    (".m2ts", "video/mp2t"),
    (".m4v", "video/mp4"),
    (".mkv", "video/x-matroska"),
    (".mov", "video/quicktime"),
    (".mp4", "video/mp4"),
    (".ogv", "video/ogg"),
    (".webm", "video/webm"),
];
const AUDIO_TYPES: &[(&str, &str)] = &[
    (".mp3", "audio/mpeg"),
    (".wav", "audio/wav"),
    (".ogg", "audio/ogg"),
    (".oga", "audio/ogg"),
    (".flac", "audio/flac"),
    (".aac", "audio/aac"),
    (".m4a", "audio/mp4"),
    (".opus", "audio/ogg"),
    (".aiff", "audio/aiff"),
    (".webm-audio", "audio/webm"),
    (".weba", "audio/webm"),
];
const DOCUMENT_TYPES: &[(&str, &str)] = &[
    (".htm", "text/html"),
    (".html", "text/html"),
    (".pdf", "application/pdf"),
];
const FONT_TYPES: &[(&str, &str)] = &[
    (".ttf", "font/ttf"),
    (".otf", "font/otf"),
    (".woff", "font/woff"),
    (".woff2", "font/woff2"),
];
const BINARY_TYPES: &[(&str, &str)] = &[
    (".zip", "application/zip"),
    (".jar", "application/java-archive"),
    (".tar", "application/x-tar"),
    (".gz", "application/gzip"),
    (".tgz", "application/gzip"),
    (".dmg", "application/x-apple-diskimage"),
    (".sqlite", "application/vnd.sqlite3"),
    (".sqlite3", "application/vnd.sqlite3"),
    (".db", "application/vnd.sqlite3"),
];

fn find(table: &[(&str, &'static str)], extension: &str) -> Option<&'static str> {
    table
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(extension))
        .map(|(_, mime)| *mime)
}

/// The type a file is served and previewed as, by its extension (with the dot).
#[must_use]
pub fn preview_mime_type(extension: &str) -> Option<&'static str> {
    [
        IMAGE_TYPES,
        VIDEO_TYPES,
        AUDIO_TYPES,
        DOCUMENT_TYPES,
        FONT_TYPES,
        BINARY_TYPES,
    ]
    .iter()
    .find_map(|table| find(table, extension))
}

/// Whether a file may be the page a workspace preview opens.
#[must_use]
pub fn is_preview_entry_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    [IMAGE_TYPES, DOCUMENT_TYPES, FONT_TYPES, BINARY_TYPES]
        .iter()
        .any(|table| {
            table
                .iter()
                .any(|(extension, _)| lower.ends_with(extension))
        })
}

/// An image a picker offers as a project icon.
#[must_use]
pub fn is_project_icon_path(path: &str) -> bool {
    lower_extension(path).is_some_and(|extension| {
        extension == ".icns" || IMAGE_TYPES.iter().any(|(known, _)| *known == extension)
    })
}

#[must_use]
pub fn image_type_from_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// The type the first bytes of an extensionless file give away.
#[must_use]
pub fn header_mime_type(bytes: &[u8]) -> Option<&'static str> {
    if let Some(image) = image_type_from_bytes(bytes) {
        return Some(image);
    }
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        return Some("application/zip");
    }
    if bytes.starts_with(b"%PDF-") {
        return Some("application/pdf");
    }
    if bytes.starts_with(b"SQLite format 3\0") {
        return Some("application/vnd.sqlite3");
    }
    let rest = bytes.strip_prefix(b"#!")?;
    let line = rest.split(|&b| b == b'\n').next().unwrap_or_default();
    let line = String::from_utf8_lossy(line);
    interpreter_mime_type(interpreter(line.trim())?)
}

fn interpreter(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    let program = words.next()?.rsplit('/').next()?;
    if program != "env" {
        return Some(program);
    }
    while let Some(word) = words.next() {
        if let Some(option) = word.strip_prefix('-') {
            // These take the next word as their value; -S hands over the command itself.
            if matches!(option, "-argv0" | "-unset" | "-chdir")
                || (!option.starts_with('-')
                    && option.trim_start_matches(['i', 'v', '0']).len() == 1
                    && option.ends_with(['u', 'a', 'C', 'P']))
            {
                words.next();
            }
        } else if !word.contains('=') {
            return word.rsplit('/').next();
        }
    }
    None
}

fn has_word(name: &str, stem: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    name.match_indices(stem).any(|(at, _)| {
        let before = name[..at].chars().next_back();
        let after =
            name[at + stem.len()..].trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        !before.is_some_and(word) && !after.chars().next().is_some_and(word)
    })
}

fn interpreter_mime_type(name: &str) -> Option<&'static str> {
    if has_word(name, "python") {
        Some("text/x-python")
    } else if has_word(name, "node") || has_word(name, "nodejs") {
        Some("text/javascript")
    } else if has_word(name, "ruby") {
        Some("text/x-ruby")
    } else if name
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|part| matches!(part, "sh" | "bash" | "zsh" | "fish"))
        || matches!(name, "ash" | "dash" | "ksh" | "ksh88" | "ksh93" | "mksh")
    {
        Some("text/x-shellscript")
    } else {
        None
    }
}
