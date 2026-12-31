//! Which editors are installed, and the program that starts each. Blocking.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use vanish_contracts::EditorId;
use vanish_terminal::process::{OutputMode, RunInput, RunOutput, run};

use super::table::{Editor, Style};
use crate::env::HostEnv;

const PROBE_LIMIT: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Program {
    pub(crate) path: PathBuf,
    pub(crate) args: &'static [&'static str],
}

/// One installation scan. A missing folder need not be opened again for each editor.
#[derive(Default)]
pub(super) struct Scan {
    listings: HashMap<PathBuf, Vec<String>>,
}

impl Scan {
    fn entries(&mut self, folder: &Path) -> &[String] {
        self.listings.entry(folder.to_owned()).or_insert_with(|| {
            let mut names: Vec<String> = std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .collect();
            names.sort();
            names
        })
    }

    pub(super) fn find(&mut self, editor: &Editor, env: &HostEnv) -> Option<Program> {
        if editor.commands.is_empty() {
            return None;
        }
        let path = if cfg!(windows) {
            windows(editor, env, self)
        } else {
            linux(editor, env, self)
        }?;
        let args = if editor.id == EditorId::Kiro && is_ide_launcher(&path) {
            &[]
        } else {
            editor.args
        };
        Some(Program { path, args })
    }
}

fn lower_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

fn is_batch(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
}

/// The nearest folder named after Zed tells the channel, also below a user named zedpreview.
fn is_prerelease_zed(path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .map(lower_name)
        .find(|folder| folder.contains("zed"))
        .is_some_and(|folder| folder.contains("nightly") || folder.contains("preview"))
}

/// The launcher of an IDE lies in `resources/app/bin`, or in a `bin` beside `resources/app`.
fn is_ide_launcher(path: &Path) -> bool {
    let real = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let Some(install) = real.parent().and_then(Path::parent) else {
        return false;
    };
    let app = lower_name(install) == "app"
        && install
            .parent()
            .is_some_and(|parent| lower_name(parent) == "resources");
    app || install.join("resources").join("app").exists()
}

/// JetBrains puts `idea.bat` on PATH with `idea64.exe` beside it. Every piped line of the script
/// opens a console window of its own, so the program is started instead.
fn jetbrains_program(launcher: PathBuf, command: &str) -> PathBuf {
    if !is_batch(&launcher) {
        return launcher;
    }
    [format!("{command}64.exe"), format!("{command}.exe")]
        .iter()
        .map(|name| launcher.with_file_name(name))
        .find(|program| program.is_file())
        .unwrap_or(launcher)
}

fn windows(editor: &Editor, env: &HostEnv, scan: &mut Scan) -> Option<PathBuf> {
    let on_path = || {
        editor
            .commands
            .iter()
            .flat_map(|command| env.find_all(command))
    };
    let found = match editor.style {
        // A stable Zed behind a preview on PATH is still the one to open.
        _ if editor.id == EditorId::Zed => on_path()
            .find(|path| !is_prerelease_zed(path))
            .or_else(|| on_path().next()),
        Style::JetBrains => editor
            .commands
            .iter()
            .find_map(|command| Some(jetbrains_program(env.find(command)?, command))),
        _ => editor.commands.iter().find_map(|command| env.find(command)),
    };
    found.or_else(|| {
        windows_installs(editor, env, scan)
            .into_iter()
            .find(|path| path.is_file())
    })
}

fn windows_installs(editor: &Editor, env: &HostEnv, scan: &mut Scan) -> Vec<PathBuf> {
    let Some(command) = editor.commands.first() else {
        return Vec::new();
    };
    let local = env.get("LOCALAPPDATA").map(PathBuf::from);
    let programs = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"];
    let roots: Vec<PathBuf> = local
        .iter()
        .map(|local| local.join("Programs"))
        .chain(
            programs
                .iter()
                .filter_map(|name| env.get(name))
                .map(PathBuf::from),
        )
        .collect();
    let mut candidates = Vec::new();
    if editor.style == Style::JetBrains {
        let toolbox = local.map(|local| local.join("JetBrains/Toolbox/scripts"));
        candidates.extend(toolbox.iter().map(|dir| dir.join(format!("{command}.cmd"))));
        for folder in roots
            .iter()
            .flat_map(|root| [root.clone(), root.join("JetBrains")])
        {
            for entry in scan.entries(&folder) {
                let versioned = |name: &&str| {
                    entry
                        .strip_prefix(*name)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                };
                if editor.folders.iter().any(versioned) {
                    let bin = folder.join(entry).join("bin");
                    candidates.push(bin.join(format!("{command}64.exe")));
                    candidates.push(bin.join(format!("{command}.exe")));
                }
            }
        }
        if let Some(toolbox) = toolbox {
            candidates.extend(numbered_scripts(scan, &toolbox, command, ".cmd"));
        }
        return candidates;
    }
    for install in roots
        .iter()
        .flat_map(|root| editor.folders.iter().map(|name| root.join(name)))
    {
        for bin in ["resources/app/bin", "bin"] {
            candidates.push(install.join(bin).join(format!("{command}.cmd")));
            candidates.push(install.join(bin).join("code.cmd"));
        }
        if editor.id == EditorId::Zed {
            candidates.push(install.join("bin").join("zed.exe"));
            candidates.push(install.join("zed.exe"));
        }
    }
    candidates
}

/// The Toolbox names a script `idea1` while `idea` is taken and keeps that name afterwards.
fn numbered_scripts(scan: &mut Scan, folder: &Path, command: &str, suffix: &str) -> Vec<PathBuf> {
    let mut names: Vec<_> = scan
        .entries(folder)
        .iter()
        .filter(|name| {
            let number = name
                .strip_prefix(command)
                .and_then(|rest| rest.strip_suffix(suffix));
            number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    names.sort_by_key(|name| name.len());
    names.into_iter().map(|name| folder.join(name)).collect()
}

fn linux(editor: &Editor, env: &HostEnv, scan: &mut Scan) -> Option<PathBuf> {
    let home = env.home();
    let mut folders: Vec<PathBuf> = home.iter().map(|home| home.join(".local/bin")).collect();
    folders.extend(["/usr/local/bin", "/usr/bin", "/snap/bin"].map(PathBuf::from));
    let in_folders = |name: &str, folders: &[PathBuf]| -> Vec<PathBuf> {
        let paths = folders.iter().map(|folder| folder.join(name));
        paths
            .filter_map(|path| env.find(&path.to_string_lossy()))
            .collect()
    };
    match editor.id {
        // OpenZFS also has a `zed`, and distributions therefore call the editor `zeditor`.
        EditorId::Zed => {
            let all = |name| [env.find_all(name), in_folders(name, &folders)].concat();
            let zeditor = all("zeditor").into_iter().next();
            zeditor.or_else(|| first_that_answers(all("zed"), Some("Zed")))
        }
        // The Cursor agent installs a `cursor` script that fails where no IDE is installed.
        EditorId::Cursor => {
            let all = [env.find_all("cursor"), in_folders("cursor", &folders)].concat();
            // In WSL the Windows launcher downloads a server before it answers, so one that lies
            // where the IDE puts it is not asked.
            if env.is_wsl()
                && let Some(launcher) = all.iter().find(|path| is_ide_launcher(path))
            {
                return Some(launcher.clone());
            }
            first_that_answers(all, None)
        }
        _ => {
            let on_path = editor.commands.iter().find_map(|command| env.find(command));
            if on_path.is_some() {
                return on_path;
            }
            let data = env.get("XDG_DATA_HOME").map(PathBuf::from);
            let toolbox = (editor.style == Style::JetBrains)
                .then(|| data.or_else(|| Some(home.as_ref()?.join(".local/share"))))
                .flatten()
                .map(|data| data.join("JetBrains/Toolbox/scripts"));
            folders.extend(toolbox.clone());
            let command = editor.commands.first()?;
            editor
                .commands
                .iter()
                .find_map(|command| in_folders(command, &folders).into_iter().next())
                .or_else(|| {
                    let scripts = numbered_scripts(scan, toolbox.as_ref()?, command, "");
                    scripts
                        .iter()
                        .find_map(|path| env.find(&path.to_string_lossy()))
                })
                .or_else(|| {
                    let shell_launcher = || env.find(&format!("{command}.sh"));
                    (editor.style == Style::JetBrains)
                        .then(shell_launcher)
                        .flatten()
                })
        }
    }
}

/// The first program that answers `--version`. A slow answer counts only where no text is expected.
fn first_that_answers(paths: Vec<PathBuf>, expected: Option<&str>) -> Option<PathBuf> {
    let mut asked: Vec<PathBuf> = Vec::new();
    paths.into_iter().find(|path| {
        if asked.contains(path) {
            return false;
        }
        asked.push(path.clone());
        match probe(&path.to_string_lossy(), &["--version"], &[]) {
            Some(answer) if answer.timed_out => expected.is_none(),
            Some(answer) => {
                answer.code == Some(0)
                    && expected.is_none_or(|text| answer.stdout.starts_with(text))
            }
            None => false,
        }
    })
}

/// Runs a short command from a blocking thread. `None` when it cannot start.
pub(crate) fn probe(program: &str, args: &[&str], without: &[&str]) -> Option<RunOutput> {
    let input = RunInput {
        command: program.to_owned(),
        args: args.iter().map(|&arg| arg.to_owned()).collect(),
        env: without
            .iter()
            .map(|&name| (name.to_owned(), None))
            .collect(),
        timeout: PROBE_LIMIT,
        timeout_behavior: vanish_terminal::process::TimeoutBehavior::TimedOutResult,
        output_mode: OutputMode::Truncate,
        ..RunInput::default()
    };
    tokio::runtime::Handle::try_current()
        .ok()?
        .block_on(run(input))
        .ok()
}

/// The standard output of a short command that succeeded.
#[cfg(unix)]
pub(crate) fn answer(program: &str, args: &[&str]) -> Option<String> {
    let output = probe(program, args, &[])?;
    (output.code == Some(0) && !output.timed_out).then_some(output.stdout)
}

#[cfg(test)]
#[cfg(windows)]
mod tests {
    use super::*;
    use crate::editors::table;

    fn put(root: &Path, file: &str) -> PathBuf {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        path
    }

    fn env(root: &Path, path: &[&str]) -> HostEnv {
        let folders: Vec<String> = path
            .iter()
            .map(|p| root.join(p).to_string_lossy().into_owned())
            .collect();
        let text = |path: &str| root.join(path).to_string_lossy().into_owned();
        HostEnv(
            [
                ("Path".to_owned(), folders.join(";")),
                ("PATHEXT".to_owned(), ".COM;.EXE;.BAT;.CMD".to_owned()),
                ("LOCALAPPDATA".to_owned(), text("local")),
                ("ProgramFiles".to_owned(), text("programs")),
            ]
            .into(),
        )
    }

    fn found(id: EditorId, env: &HostEnv) -> Option<PathBuf> {
        let same = |path: PathBuf| path.to_string_lossy().replace('/', "\\").to_lowercase();
        Scan::default()
            .find(table::get(id).unwrap(), env)
            .map(|p| PathBuf::from(same(p.path)))
    }

    fn lower(path: PathBuf) -> Option<PathBuf> {
        Some(PathBuf::from(
            path.to_string_lossy().replace('/', "\\").to_lowercase(),
        ))
    }

    #[test]
    fn one_scan_visits_each_install_folder_once_including_misses() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut env = env(root, &[]);
        for name in ["ProgramFiles(x86)", "ProgramW6432"] {
            env.0
                .insert(name.into(), root.join(name).to_string_lossy().into_owned());
        }
        let scripts = "local/JetBrains/Toolbox/scripts";
        put(root, &format!("{scripts}/idea12.cmd"));
        let first = put(root, &format!("{scripts}/idea3.cmd"));
        let mut scan = Scan::default();
        let mut separate = 0;
        for editor in table::EDITORS
            .iter()
            .filter(|e| e.style == Style::JetBrains)
        {
            let mut single = Scan::default();
            let expected = single.find(editor, &env);
            separate += single.listings.len();
            assert_eq!(scan.find(editor, &env), expected);
        }
        let idea = table::get(EditorId::Idea).unwrap();
        assert_eq!(scan.find(idea, &env).unwrap().path, first);
        println!("Directory reads: {separate} -> {}", scan.listings.len());
        assert_eq!(scan.listings.len(), 9);
        let installed = put(root, "ProgramW6432/JetBrains/IntelliJ IDEA/bin/idea64.exe");
        assert_eq!(scan.find(idea, &env).unwrap().path, first);
        assert_eq!(Scan::default().find(idea, &env).unwrap().path, installed);
    }

    #[test]
    fn the_right_one_of_several_installs_is_started() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Zed: the preview is first on PATH.
        let preview = put(root, "Zed Preview/bin/zed.exe");
        let both = env(root, &["Zed Preview/bin", "Zed/bin"]);
        assert_eq!(found(EditorId::Zed, &both), lower(preview));
        let stable = put(root, "Zed/bin/zed.exe");
        assert_eq!(found(EditorId::Zed, &both), lower(stable));

        // JetBrains: the script on PATH gives way to the program beside it.
        let script = put(root, "idea/bin/idea.bat");
        let on_path = env(root, &["idea/bin"]);
        assert_eq!(found(EditorId::Idea, &on_path), lower(script));
        let program = put(root, "idea/bin/idea64.exe");
        assert_eq!(found(EditorId::Idea, &on_path), lower(program));

        // Not on PATH: the versioned folder before a numbered Toolbox script.
        let none = env(root, &[]);
        assert_eq!(found(EditorId::Rider, &none), None);
        put(root, "local/JetBrains/Toolbox/scripts/rider-notes.cmd");
        let numbered = put(root, "local/JetBrains/Toolbox/scripts/rider1.cmd");
        assert_eq!(found(EditorId::Rider, &none), lower(numbered));
        let rider = put(
            root,
            "programs/JetBrains/JetBrains Rider 2026.2/bin/rider64.exe",
        );
        assert_eq!(found(EditorId::Rider, &none), lower(rider));
    }

    #[test]
    fn only_the_kiro_router_is_told_to_open_the_ide() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        put(root, "cli/kiro.exe");
        put(root, "ide/resources/app/bin/kiro.cmd");
        let args = |path: &str| {
            Scan::default()
                .find(table::get(EditorId::Kiro).unwrap(), &env(root, &[path]))
                .unwrap()
                .args
        };
        assert_eq!(args("cli"), ["ide"]);
        assert!(args("ide/resources/app/bin").is_empty());
    }
}
