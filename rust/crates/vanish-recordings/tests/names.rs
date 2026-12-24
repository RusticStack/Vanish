//! No name of T3 Code is left in what Vanish shows, sends or writes to disk.

use std::path::{Path, PathBuf};

use vanish_recordings::renamed;

/// Folders with recordings, with the scripts that ran the TypeScript original for them, and with
/// what is not ours.
const FOLDERS: [&str; 7] = [
    "fixtures",
    "record",
    "oracle",
    "original",
    "node_modules",
    "target",
    "build",
];

/// Files that may name T3 Code, and why.
const ALLOWED: [(&str, &str); 10] = [
    ("vanish-recordings/", "this is the translation"),
    (
        "vanish-settings/src/paths.rs",
        "folders of T3 Code are never touched",
    ),
    (
        "vanish-settings/tests/folders.rs",
        "folders of T3 Code are never touched",
    ),
    (
        "vanish-settings/tests/cleanup.rs",
        "folders of T3 Code are never touched",
    ),
    (
        "vanish-settings/src/cleanup/inspect.rs",
        "its checkpoints hold no work of the user",
    ),
    ("vanish-settings/README.md", "says both"),
    (
        "vanish-orca/src/claude.rs",
        "a title T3 Code left in the records of Claude Code",
    ),
    (
        "app/scripts/licenses.mjs",
        "the license of T3 Code goes along",
    ),
    (
        "vanish-native/src/settings/licenses.json",
        "the license of T3 Code goes along",
    ),
    (
        "vanish-client/tests/ts_server.rs",
        "starts the TypeScript server",
    ),
];

const TEXT: [&str; 17] = [
    "rs", "toml", "md", "js", "mjs", "ts", "tsx", "css", "json", "ndjson", "html", "sh", "sql",
    "kt", "xml", "gradle", "yml",
];

fn files(folder: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let (path, name) = (entry.path(), entry.file_name());
        let name = name.to_string_lossy();
        if entry.file_type()?.is_dir() {
            let skipped =
                name.starts_with('.') || FOLDERS.contains(&&*name) || name.ends_with("_record");
            if !skipped {
                files(&path, found)?;
            }
        } else if path
            .extension()
            .is_some_and(|kind| TEXT.iter().any(|text| kind == *text))
        {
            found.push(path);
        }
    }
    Ok(())
}

#[test]
fn the_sources_have_no_name_of_the_original() -> std::io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut found = Vec::new();
    for folder in ["rust", "app"] {
        let folder = root.join(folder);
        if folder.exists() {
            files(&folder, &mut found)?;
        }
    }
    let mut wrong = Vec::new();
    for path in found {
        let name = path.strip_prefix(&root).unwrap_or(&path);
        let name = name.to_string_lossy().replace('\\', "/");
        if ALLOWED.iter().any(|(allowed, _)| name.contains(allowed)) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (at, line) in text.lines().enumerate() {
            if renamed(line) != line {
                wrong.push(format!("{name}:{}: {}", at + 1, line.trim()));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "names of T3 Code (say Vanish, or add the file to ALLOWED with a reason):\n{}",
        wrong.join("\n")
    );
    Ok(())
}
