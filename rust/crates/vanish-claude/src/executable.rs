//! Finds the user's `claude`. On Windows the SDK neither searches `PATH` nor runs launcher
//! scripts, so both are followed here to the program behind them. Replaces
//! `ClaudeExecutable.ts`.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// What to hand the SDK and `claude auth` for the configured command. `env` is the account's
/// environment, whose `PATH` is searched.
#[cfg(not(windows))]
#[must_use]
pub fn resolve(command: &str, _env: &BTreeMap<String, String>) -> PathBuf {
    // Spawning searches `PATH` on its own here.
    PathBuf::from(command)
}

/// What to hand the SDK and `claude auth` for the configured command. `env` is the account's
/// environment, whose `PATH` is searched.
#[cfg(windows)]
#[must_use]
pub fn resolve(command: &str, env: &BTreeMap<String, String>) -> PathBuf {
    windows::resolve(command, env)
}

#[cfg(windows)]
mod windows {
    use std::collections::BTreeMap;
    use std::path::{Component, Path, PathBuf};

    /// npm ships `bin/claude.exe`, or `cli.js` in older versions; WinGet's launcher forwards to
    /// the program under `..\Packages`.
    const PACKAGE_ENTRIES: [&str; 3] = [
        r"node_modules\@anthropic-ai\claude-code\bin\claude.exe",
        r"node_modules\@anthropic-ai\claude-code\cli.js",
        r"..\Packages\Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe\claude.exe",
    ];

    fn variable<'a>(env: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
        env.iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn extension(path: &Path) -> String {
        path.extension().map_or_else(String::new, |e| {
            format!(".{}", e.to_string_lossy().to_ascii_lowercase())
        })
    }

    fn on_path(command: &str, env: &BTreeMap<String, String>) -> Option<PathBuf> {
        let extensions: Vec<String> = variable(env, "PATHEXT")
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let names: Vec<String> = if extensions.contains(&extension(Path::new(command))) {
            vec![command.to_owned()]
        } else {
            extensions.iter().map(|e| format!("{command}{e}")).collect()
        };
        if command.contains(['/', '\\']) {
            return names.iter().map(PathBuf::from).find(|p| p.is_file());
        }
        variable(env, "PATH")?
            .split(';')
            .map(|dir| dir.trim().trim_matches('"'))
            .filter(|dir| !dir.is_empty())
            .flat_map(|dir| names.iter().map(move |name| Path::new(dir).join(name)))
            .find(|p| p.is_file())
    }

    fn join(dir: &Path, relative: &str) -> PathBuf {
        let mut path = dir.to_path_buf();
        for component in Path::new(relative).components() {
            match component {
                Component::ParentDir => {
                    path.pop();
                }
                Component::Normal(part) => path.push(part),
                _ => {}
            }
        }
        path
    }

    /// The `<target>` of a line ending `"<prefix><target>"  %*`, with what precedes it.
    fn forwarded<'a>(line: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
        let line = line.trim_end().strip_suffix("%*")?;
        let quoted = line.trim_end_matches([' ', '\t']);
        if quoted.len() == line.len() {
            return None;
        }
        let quoted = quoted.strip_suffix('"')?;
        let at = quoted.rfind('"')?;
        let target = quoted[at..].strip_prefix(&format!("\"{prefix}"))?;
        (!target.is_empty() && !target.contains('%')).then_some((&quoted[..at], target))
    }

    fn is_node(command: &str) -> bool {
        let command = command.trim_start().trim_start_matches('@');
        let command = command.trim_matches('"').to_ascii_lowercase();
        let name = command.rsplit(['/', '\\']).next().unwrap_or_default();
        name == "node" || name == "node.exe"
    }

    fn is_script(target: &str) -> bool {
        target.ends_with(".js") || target.ends_with(".mjs")
    }

    /// Where a pnpm or npm launcher script points. `Some(None)`: it names a target we cannot use.
    fn launcher_target(script: &str, dir: &Path) -> Option<Option<PathBuf>> {
        // pnpm installs under a content-hashed folder, so only the launcher knows where.
        for line in script.lines() {
            if let Some(("@", target)) = forwarded(line, r"%~dp0\") {
                let path = join(dir, target);
                let stock = path
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(r"\node_modules\@anthropic-ai\claude-code\bin\claude.exe");
                return Some(stock.then_some(path));
            }
        }
        let pnpm = script.lines().find_map(|line| {
            let (before, target) = forwarded(line, r"%~dp0\")?;
            let runner = before.trim_end();
            (runner.len() < before.len() && is_node(runner) && is_script(target))
                .then(|| join(dir, target))
        });
        let npm = || {
            script.lines().find_map(|line| {
                let (before, target) = forwarded(line, r"%dp0%\")?;
                (before.trim_end().ends_with(r#""%_prog%""#) && is_script(target))
                    .then(|| join(dir, target))
            })
        };
        pnpm.or_else(npm).map(Some)
    }

    pub(super) fn resolve(command: &str, env: &BTreeMap<String, String>) -> PathBuf {
        let Some(found) = on_path(command, env) else {
            return PathBuf::from(command);
        };
        let extension = extension(&found);
        if ![".cmd", ".bat", ".ps1"].contains(&extension.as_str()) {
            return found;
        }
        let dir = found.parent().unwrap_or(Path::new("."));
        if let Some(Some(target)) = std::fs::read_to_string(&found)
            .ok()
            .and_then(|s| launcher_target(&s, dir))
            && target.is_file()
        {
            return target;
        }
        // npm keeps every package in one folder, so only a claude launcher may take stock entries.
        let is_claude = found
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(format!("claude{extension}")));
        if is_claude
            && let Some(entry) = PACKAGE_ENTRIES
                .iter()
                .map(|e| join(dir, e))
                .find(|p| p.is_file())
        {
            return entry;
        }
        tracing::warn!(
            "no package entry next to the Claude launcher script; the SDK cannot run scripts"
        );
        PathBuf::from(command)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn follows_launchers_to_the_program() {
            let root = tempfile::tempdir().expect("temp dir");
            let dir = root.path().join("bin");
            let stock = dir.join(r"node_modules\@anthropic-ai\claude-code\bin");
            std::fs::create_dir_all(&stock).expect("dirs");
            std::fs::write(stock.join("claude.exe"), "").expect("exe");
            std::fs::write(dir.join("claude.cmd"), "@echo off\r\n").expect("cmd");
            std::fs::write(dir.join("wrapper.js"), "").expect("js");
            std::fs::write(
                dir.join("wrap.cmd"),
                "@ECHO off\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\wrapper.js\" %*\r\n",
            )
            .expect("npm shim");
            let env = BTreeMap::from([("Path".to_owned(), dir.display().to_string())]);
            assert_eq!(resolve("claude", &env), stock.join("claude.exe"));
            assert_eq!(resolve("wrap", &env), dir.join("wrapper.js"));
            assert_eq!(resolve("absent", &env), PathBuf::from("absent"));
        }
    }
}
