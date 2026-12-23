//! File formats whose diffs are never shown or counted as text.

/// Git calls a file binary only when its first 8 KB hold a NUL byte, so a PDF or an image with a
/// text-looking header would get a line count. `.svg` is XML and `.db` is shared with plain text.
const BINARY_EXTENSIONS: &[&str] = &[
    "aac",
    "aiff",
    "apng",
    "avi",
    "avif",
    "bmp",
    "dmg",
    "docx",
    "epub",
    "flac",
    "gif",
    "gz",
    "heic",
    "heif",
    "ico",
    "jar",
    "jfif",
    "jpeg",
    "jpg",
    "m2t",
    "m2ts",
    "m4a",
    "m4v",
    "mkv",
    "mov",
    "mp3",
    "mp4",
    "odp",
    "ods",
    "odt",
    "oga",
    "ogg",
    "ogv",
    "opus",
    "otf",
    "pdf",
    "png",
    "pptx",
    "sqlite",
    "sqlite3",
    "tar",
    "tgz",
    "tif",
    "tiff",
    "ttf",
    "wav",
    "weba",
    "webm",
    "webm-audio",
    "webp",
    "woff",
    "woff2",
    "xlsx",
    "zip",
];

/// Marks a diff that was cut off at its byte limit; it stays last.
const TRUNCATED_MARKER: &str = "\n\n[truncated]";

/// Whether a path names a format that is binary whatever its first bytes look like.
#[must_use]
pub fn is_binary_format(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        BINARY_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

fn path_token(line: &str) -> &str {
    line.strip_suffix('\t').unwrap_or(line)
}

fn is_link_mode_line(line: &str) -> bool {
    let Some(mode) = line
        .strip_suffix("120000")
        .or_else(|| line.strip_suffix("160000"))
    else {
        return false;
    };
    let Some(before) = mode.strip_suffix(' ') else {
        return false;
    };
    before == "new file mode:"
        || before == "new file mode"
        || before == "deleted file mode"
        || before.starts_with("index ")
}

/// Clients count a patch's lines, so a binary format's text hunks become the line Git prints for
/// a file it detects as binary.
#[must_use]
pub fn collapse_binary_patches(output: String) -> String {
    let patch = output.strip_suffix(TRUNCATED_MARKER);
    let truncated = patch.is_some();
    let patch = patch.unwrap_or(&output);
    let lines: Vec<&str> = patch.split('\n').collect();
    let mut kept: Option<Vec<String>> = None;
    let mut in_header = false;
    let mut skipping = false;
    for (index, &line) in lines.iter().enumerate() {
        if line.starts_with("diff --git ") {
            in_header = true;
            skipping = false;
        } else if skipping {
            continue;
        } else if in_header && is_link_mode_line(line) {
            // A symlink's target path or a gitlink's commit ID is text even for image-like names.
            in_header = false;
        } else if line.starts_with("@@") {
            in_header = false;
        } else if in_header
            && line.starts_with("--- ")
            && let Some(next) = lines.get(index + 1).filter(|next| next.starts_with("+++ "))
        {
            let old = path_token(&line[4..]);
            let new = path_token(&next[4..]);
            let path = if new == "/dev/null" { old } else { new };
            let path = path.strip_prefix('"').unwrap_or(path);
            let path = path.strip_suffix('"').unwrap_or(path);
            if is_binary_format(path) {
                let kept = kept.get_or_insert_with(|| {
                    lines[..index]
                        .iter()
                        .map(|line| (*line).to_owned())
                        .collect()
                });
                kept.push(format!("Binary files {old} and {new} differ"));
                skipping = true;
                continue;
            }
        }
        if let Some(kept) = kept.as_mut() {
            kept.push(line.to_owned());
        }
    }
    let Some(kept) = kept else {
        return output;
    };
    let mut result = kept.join("\n");
    // A skipped last section also skipped the patch's final newline.
    if skipping && patch.ends_with('\n') {
        result.push('\n');
    }
    if truncated {
        result.push_str(TRUNCATED_MARKER);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(lines: &[&str]) -> String {
        lines.join("\n")
    }

    #[test]
    fn replaces_text_hunks_of_a_binary_format() {
        let input = patch(&[
            "diff --git a/Watch Later.pdf b/Watch Later.pdf",
            "new file mode 100644",
            "index 0000000..1111111",
            "--- /dev/null",
            "+++ b/Watch Later.pdf\t",
            "@@ -0,0 +1,2 @@",
            "+%PDF-1.4",
            "+diff --git looks like a header only without the plus",
            "diff --git a/notes.txt b/notes.txt",
            "index 2222222..3333333 100644",
            "--- a/notes.txt",
            "+++ b/notes.txt",
            "@@ -1 +1 @@",
            "-old",
            "+new",
            "",
        ]);
        let expected = patch(&[
            "diff --git a/Watch Later.pdf b/Watch Later.pdf",
            "new file mode 100644",
            "index 0000000..1111111",
            "Binary files /dev/null and b/Watch Later.pdf differ",
            "diff --git a/notes.txt b/notes.txt",
            "index 2222222..3333333 100644",
            "--- a/notes.txt",
            "+++ b/notes.txt",
            "@@ -1 +1 @@",
            "-old",
            "+new",
            "",
        ]);
        assert_eq!(collapse_binary_patches(input), expected);
    }

    #[test]
    fn keeps_the_final_newline_when_the_binary_file_is_last() {
        let input = patch(&[
            "diff --git a/old.png b/old.png",
            "deleted file mode 100644",
            "index 1111111..0000000",
            "--- a/old.png",
            "+++ /dev/null",
            "@@ -1 +0,0 @@",
            "-PNG",
            "",
        ]);
        let expected = patch(&[
            "diff --git a/old.png b/old.png",
            "deleted file mode 100644",
            "index 1111111..0000000",
            "Binary files a/old.png and /dev/null differ",
            "",
        ]);
        assert_eq!(collapse_binary_patches(input), expected);
    }

    #[test]
    fn keeps_a_truncation_marker_last() {
        let input = patch(&[
            "diff --git a/scan.pdf b/scan.pdf",
            "new file mode 100644",
            "index 0000000..1111111",
            "--- /dev/null",
            "+++ b/scan.pdf",
            "@@ -0,0 +1,9 @@",
            "+%PDF-1.4",
            "",
            "[truncated]",
        ]);
        let expected = patch(&[
            "diff --git a/scan.pdf b/scan.pdf",
            "new file mode 100644",
            "index 0000000..1111111",
            "Binary files /dev/null and b/scan.pdf differ",
            "",
            "[truncated]",
        ]);
        assert_eq!(collapse_binary_patches(input), expected);
    }

    #[test]
    fn exempts_db_but_not_sqlite() {
        assert!(!is_binary_format("zones/example.com.db"));
        assert!(is_binary_format("data/app.sqlite"));
        assert!(is_binary_format("data/app.sqlite3"));
    }
}
