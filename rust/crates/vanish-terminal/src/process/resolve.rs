//! Finding the file a command name stands for.

use std::path::{Path, PathBuf};

use crate::env;
use crate::types::Env;

fn is_runnable(path: &Path) -> bool {
    // Windows Store app aliases cannot be followed, only seen.
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0 && !metadata.is_dir())
    }
    #[cfg(windows)]
    {
        !metadata.is_dir()
    }
}

/// The path of `name` as the shell would find it: `env`'s PATH (and PATHEXT on Windows),
/// relative entries taken from `cwd`.
pub fn find_program(name: &str, env: &Env, cwd: &Path) -> Option<PathBuf> {
    let extensions: Vec<String> = if cfg!(windows) && Path::new(name).extension().is_none() {
        env::get(env, "PATHEXT")
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        vec![String::new()]
    };
    let with_extension = |base: PathBuf| {
        extensions.iter().find_map(|extension| {
            let mut candidate = base.clone().into_os_string();
            candidate.push(extension);
            let candidate = PathBuf::from(candidate);
            is_runnable(&candidate).then_some(candidate)
        })
    };
    if name.contains('/') || cfg!(windows) && name.contains(['\\', ':']) {
        return with_extension(cwd.join(name));
    }
    // With no PATH, execvp searches the system default, never the working directory.
    let default = if cfg!(windows) { "" } else { "/bin:/usr/bin" };
    let path = env::get(env, "PATH").unwrap_or(default);
    let separator = if cfg!(windows) { ';' } else { ':' };
    path.split(separator)
        .filter(|entry| !cfg!(windows) || !entry.is_empty())
        .find_map(|entry| with_extension(cwd.join(entry.trim_matches('"')).join(name)))
}
