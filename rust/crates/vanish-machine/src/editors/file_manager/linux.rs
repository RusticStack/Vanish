//! The desktop's file manager, or Explorer when this Linux runs inside Windows.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use vanish_contracts::{EditorId, ExternalLauncherBrowserSpawnError, FileManagerRevealKind};

use super::super::{Error, find, spawn_error, target_missing};
use super::{browser_error, is_web_address, literal_target, may_exist};
use crate::env::HostEnv;
use crate::launch::{self, Launch};

const DISPLAY_KEYS: [&str; 3] = ["DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY"];

pub(crate) enum Opener {
    Desktop(PathBuf),
    Explorer { program: PathBuf, distro: String },
}

impl Opener {
    pub(crate) fn reveal_kind(&self, _env: &HostEnv) -> FileManagerRevealKind {
        match self {
            Self::Desktop(_) => FileManagerRevealKind::Files,
            Self::Explorer { .. } => FileManagerRevealKind::FileExplorer,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Launch(String, Launch),
    /// Selects the file over D-Bus, or opens its folder with the program.
    Reveal(String, Launch),
}

pub(crate) fn opener(env: &HostEnv) -> Option<Opener> {
    if env.opens_on_windows()
        && let Some(distro) = env.get("WSL_DISTRO_NAME")
        && let Some(program) = env.find("explorer.exe")
    {
        return Some(Opener::Explorer {
            program,
            distro: distro.trim().to_owned(),
        });
    }
    if !env.has_display() || !opens_folders() {
        return None;
    }
    env.find("xdg-open").map(Opener::Desktop)
}

/// Without a program for folders, `xdg-open` fails unseen.
fn opens_folders() -> bool {
    // With a display, `xdg-mime` may start an X server just to name the desktop.
    let args = ["query", "default", "inode/directory"];
    find::probe("xdg-mime", &args, &["DISPLAY"]).is_some_and(|output| {
        output.code == Some(0) && !output.timed_out && !output.stdout.trim().is_empty()
    })
}

/// The display that the desktop gave the systemd user manager after this server started.
pub(crate) fn session_display() -> Vec<(String, String)> {
    let args = [
        "--user",
        "--json=short",
        "get-property",
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
        "Environment",
    ];
    let answer = find::answer("busctl", &args).unwrap_or_default();
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap_or_default();
    let lines = answer["data"].as_array().into_iter().flatten();
    lines
        .filter_map(|line| line.as_str()?.split_once('='))
        .filter(|(key, _)| DISPLAY_KEYS.contains(key))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

pub(crate) fn display_of(env: &HostEnv) -> Vec<(String, String)> {
    let value = |key: &&str| Some(((*key).to_owned(), env.get(key)?.to_owned()));
    DISPLAY_KEYS.iter().filter_map(value).collect()
}

/// A Windows path as this Linux sees it. Only `wslpath` knows where the drives are mounted.
fn from_windows(path: &str) -> String {
    let is_drive =
        matches!(path.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic());
    if !is_drive || path.contains('\0') {
        return path.to_owned();
    }
    let answer = find::answer("wslpath", &["-u", path]).unwrap_or_default();
    let translated = answer.strip_suffix('\n').unwrap_or(&answer);
    if translated.starts_with('/') {
        translated
    } else {
        path
    }
    .to_owned()
}

fn to_windows(path: &str, distro: &str) -> String {
    let answer = find::answer("wslpath", &["-w", path]).unwrap_or_default();
    match answer.trim() {
        "" => {
            let rest = path.trim_start_matches('/').replace('/', "\\");
            format!("\\\\wsl.localhost\\{distro}\\{rest}")
                .trim_end_matches('\\')
                .to_owned()
        }
        translated => translated.to_owned(),
    }
}

pub(crate) fn plan(
    target: &str,
    has_position: bool,
    reveal: bool,
    opener: Opener,
    env: &HostEnv,
) -> Result<Action, Error> {
    let path = literal_target(&from_windows(target), has_position);
    if reveal && !may_exist(&path) {
        return Err(target_missing(target));
    }
    let parent = Path::new(&path).parent().unwrap_or(Path::new(&path));
    let parent = parent.to_string_lossy().into_owned();
    let opened = if reveal { &parent } else { &path };
    Ok(match opener {
        Opener::Desktop(program) => {
            let launch = Launch {
                program,
                args: vec![opened.clone()],
                env: display_of(env),
            };
            if reveal {
                Action::Reveal(path, launch)
            } else {
                Action::Launch(path, launch)
            }
        }
        Opener::Explorer { program, distro } => {
            let powershell = env.find("powershell.exe").filter(|_| reveal);
            let launch = match powershell {
                Some(program) => {
                    let script =
                        reveal_script(&to_windows(&path, &distro), &to_windows(&parent, &distro));
                    powershell_launch(program, &script)
                }
                None => Launch {
                    program,
                    args: vec![to_windows(opened, &distro)],
                    env: Vec::new(),
                },
            };
            Action::Launch(path, launch)
        }
    })
}

/// PowerShell also ends a string at typographic apostrophes.
fn quote(text: &str) -> String {
    let mut quoted = String::from("'");
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

/// Selects the file in Explorer, or opens its folder where another file manager took over. A
/// quote is legal in a Linux name but not in Explorer's argument.
fn reveal_script(target: &str, parent: &str) -> String {
    let open_parent = format!("Invoke-Item -LiteralPath {}", quote(parent));
    if target.contains('"') {
        return open_parent;
    }
    let is_drive = matches!(parent.as_bytes(), [_, b':', b'\\']);
    let class = if is_drive { "Drive" } else { "Directory" };
    let target = quote(target);
    [
        "$ProgressPreference = 'SilentlyContinue'; $folderVerb = '",
        class,
        r#"', 'Folder' | ForEach-Object { $key = "Registry::HKEY_CLASSES_ROOT\$_\shell"; $verb = (Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue).'(default)'; if ($verb -and $verb -ne 'none') { $handler = Get-ItemProperty -LiteralPath "$key\$verb\command" -ErrorAction SilentlyContinue; if ($handler.DelegateExecute -ne '{11dbb47c-a525-400b-9e80-a54615a090c0}' -and $handler.'(default)' -notmatch '^\s*"?(?:[^"]*[\\/])?explorer\.exe(?:["\s]|$)') { $verb } } }; if ($folderVerb) { "#,
        &open_parent,
        r#" } else { Start-Process 'explorer.exe' -ArgumentList ('/select,"' + "#,
        &target,
        r#" + '"') }"#,
    ]
    .concat()
}

fn powershell_launch(program: PathBuf, script: &str) -> Launch {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let flags = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand";
    Launch {
        program,
        args: flags
            .split(' ')
            .map(str::to_owned)
            .chain([encoded])
            .collect(),
        env: Vec::new(),
    }
}

pub(crate) async fn perform(action: Action) -> Result<(), Error> {
    let (target, launch) = match action {
        Action::Launch(target, launch) => (target, launch),
        Action::Reveal(target, launch) => {
            let file = target.clone();
            if tokio::task::spawn_blocking(move || select(&file))
                .await
                .unwrap_or(false)
            {
                return Ok(());
            }
            (target, launch)
        }
    };
    launch::start(&launch)
        .map_err(|error| spawn_error(EditorId::FileManager, &target, &launch, &error))
}

fn select(target: &str) -> bool {
    let Ok(url) = url::Url::from_file_path(target) else {
        return false;
    };
    let url = String::from(url).replace('\\', "%5C").replace('"', "%22");
    let args = [
        "call",
        "--session",
        "--dest",
        "org.freedesktop.FileManager1",
        "--object-path",
        "/org/freedesktop/FileManager1",
        "--method",
        "org.freedesktop.FileManager1.ShowItems",
        &format!("[\"{url}\"]"),
        "",
    ];
    find::answer("gdbus", &args).is_some()
}

pub(crate) async fn open_url(url: &str) -> Result<(), ExternalLauncherBrowserSpawnError> {
    let env = HostEnv::current();
    let launch = if env.opens_on_windows() {
        let mounted =
            PathBuf::from("/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe");
        let found = Some(mounted).filter(|path| path.exists());
        let program = found
            .or_else(|| env.find("powershell.exe"))
            .unwrap_or_default();
        let script = format!(
            "$ProgressPreference = 'SilentlyContinue'; Start {}",
            quote(url)
        );
        powershell_launch(program, &script)
    } else {
        Launch {
            program: PathBuf::from("xdg-open"),
            args: vec![url.to_owned()],
            env: Vec::new(),
        }
    };
    if !is_web_address(url) {
        return Err(browser_error(url, &launch, &"not a web address"));
    }
    launch::start(&launch).map_err(|error| browser_error(url, &launch, &error))
}
