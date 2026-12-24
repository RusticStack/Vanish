//! Fakes of the vendors' programs, for a server started with `VANISH_FAKE_PROGRAMS`.

use std::path::{Path, PathBuf};

/// A program of this name in the folder.
pub fn install(folder: &Path, name: &str, command: &str) {
    #[cfg(windows)]
    let (file, text) = (format!("{name}.cmd"), format!("@{command} %*\r\n"));
    #[cfg(unix)]
    let (file, text) = (name.to_owned(), format!("#!/bin/sh\n{command} \"$@\"\n"));
    let program = folder.join(file);
    std::fs::write(&program, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// Node.js by its full path: the accounts' own `PATH` holds the fakes and nothing else.
fn node() -> PathBuf {
    let name = format!("node{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap();
    let found = std::env::split_paths(&path)
        .map(|folder| folder.join(&name))
        .find(|node| node.is_file());
    found.expect("this test needs Node.js")
}

/// `codex`, `agy` and `claude` in `folder`, which note in `log` how they were started. Returns the
/// folder with their code.
pub fn install_vendors(folder: &Path, log: &Path) -> PathBuf {
    std::fs::write(log, "").unwrap();
    let fakes = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake");
    let start = [node(), fakes.join("vendors.mjs"), log.to_owned()]
        .map(|path| format!("\"{}\"", path.display()))
        .join(" ");
    for name in ["codex", "agy", "claude"] {
        install(folder, name, &format!("{start} {name}"));
    }
    fakes
}
