//! `vanish service`: keeps the server of this account running in the background of a Linux computer,
//! also after the last login has ended and from the start of the computer on.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use vanish_settings::files::write_atomic;

const UNIT: &str = "vanish.service";
/// A program that does not start or cannot use its folder ends within this time.
const STARTS_WITHIN: Duration = Duration::from_secs(3);

/// `daemon-reload` makes systemd-oomd forget to watch this account (systemd/systemd#43174). The
/// same settings on the account's `-.slice` bring that back and keep it.
const RESTORE_OOMD_WATCH: &str = r#"unit=$(systemctl --user show --property=ControlGroup --value -- -.slice) || exit 0
unit=${unit##*/}
case $unit in user@*.service) ;; *) exit 0 ;; esac
show() { systemctl show --property="$1" --value "$unit"; }
[ "$(show ManagedOOMMemoryPressure)" = kill ] || exit 0
limit=$(show ManagedOOMMemoryPressureLimit)
case $limit in '' | *[!0-9]*) exit 0 ;; esac
p=$(( (limit * 10000 + 2147483648) / 4294967296 ))
set -- ManagedOOMMemoryPressure=kill "ManagedOOMMemoryPressureLimit=$((p / 100)).$(printf %02d $((p % 100)))%"
duration=$(show ManagedOOMMemoryPressureDurationUSec)
case $duration in "" | infinity | "[not set]") ;; *) set -- "$@" "ManagedOOMMemoryPressureDurationSec=$duration" ;; esac
exec systemctl --user set-property --runtime -- -.slice "$@"
"#;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// With the options of `vanish serve`.
    Install {
        base_dir: Option<PathBuf>,
        port: u16,
    },
    Status,
    Remove,
}

/// Does it and tells the outcome.
///
/// # Errors
/// What went wrong, for the user.
pub(crate) fn run(action: &Action) -> Result<String, String> {
    let file = unit_file()?;
    match action {
        Action::Install { base_dir, port } => install(&file, base_dir.as_deref(), *port),
        Action::Status => Ok(status(&file)),
        Action::Remove => remove(&file),
    }
}

fn unit_file() -> Result<PathBuf, String> {
    let set = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let config = set.filter(|folder| folder.is_absolute()).or_else(|| {
        let home = std::env::home_dir()?;
        Some(home.join(".config"))
    });
    let config = config.ok_or("This account has no home folder.")?;
    Ok(config.join("systemd/user").join(UNIT))
}

/// What a program of systemd printed. Without a login session it has to be told where the account's
/// systemd is.
fn asked(program: &str, arguments: &[&str]) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .env("LC_ALL", "C");
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        let folder = format!("/run/user/{}", rustix::process::getuid().as_raw());
        command.env("XDG_RUNTIME_DIR", folder);
    }
    let output = command
        .output()
        .map_err(|error| format!("{program} did not run: {error}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    if output.status.success() {
        Ok(text(&output.stdout))
    } else {
        Err(text(&[output.stderr, output.stdout].concat()))
    }
}

fn systemctl(arguments: &[&str]) -> Result<String, String> {
    asked("systemctl", &[&["--user"], arguments].concat())
}

fn stays_after_logout(uid: &str) -> bool {
    asked(
        "loginctl",
        &["show-user", uid, "--property=Linger", "--value"],
    )
    .is_ok_and(|answer| answer == "yes")
}

fn install(file: &Path, base_dir: Option<&Path>, port: u16) -> Result<String, String> {
    if std::env::var_os("SUDO_USER").is_some() && rustix::process::getuid().is_root() {
        return Err("Run this without sudo, as the account whose agents Vanish runs.".to_owned());
    }
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let base_dir = base_dir.map(std::path::absolute).transpose();
    let base_dir = base_dir.map_err(|error| error.to_string())?;
    let unit = unit(&program, base_dir.as_deref(), port)?;

    let uid = rustix::process::getuid().as_raw().to_string();
    if !stays_after_logout(&uid) && asked("loginctl", &["enable-linger", &uid]).is_err() {
        return Err(format!(
            "This computer ends everything of an account when it logs out. Run `sudo loginctl enable-linger {uid}` once, then try again."
        ));
    }
    // The account's systemd may only start now.
    let mut reached = systemctl(&["show-environment"]);
    for _ in 0..20 {
        if reached.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
        reached = systemctl(&["show-environment"]);
    }
    reached.map_err(|error| {
        format!("Vanish can only run in the background of a computer with systemd. {error}")
    })?;

    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    write_atomic(file, unit.as_bytes()).map_err(|error| error.to_string())?;
    reload()?;
    systemctl(&["enable", UNIT])?;
    systemctl(&["restart", UNIT])?;
    std::thread::sleep(STARTS_WITHIN);
    if systemctl(&["is-active", UNIT]).is_err() {
        return Err(format!(
            "Vanish did not start. `journalctl --user -u {UNIT}` tells why."
        ));
    }
    Ok("Vanish runs in the background now, and starts with this computer.".to_owned())
}

fn reload() -> Result<(), String> {
    systemctl(&["daemon-reload"])?;
    // Without it that watch comes back with the next start of the computer.
    drop(asked("/bin/sh", &["-c", RESTORE_OOMD_WATCH]));
    Ok(())
}

fn status(file: &Path) -> String {
    if !file.exists() {
        return "Vanish does not run in the background. `vanish service install` changes that."
            .to_owned();
    }
    let state = systemctl(&["is-active", UNIT]).unwrap_or_else(|state| state);
    let mut told = match state.as_str() {
        "active" => "Vanish runs in the background.".to_owned(),
        state => format!(
            "Vanish is set up for the background, but its state is \"{state}\". `journalctl --user -u {UNIT}` tells why."
        ),
    };
    if !stays_after_logout(&rustix::process::getuid().as_raw().to_string()) {
        told.push_str("\nIt ends when this account logs out.");
    }
    told
}

fn remove(file: &Path) -> Result<String, String> {
    if !file.exists() {
        return Ok("Vanish does not run in the background.".to_owned());
    }
    systemctl(&["disable", "--now", UNIT])?;
    std::fs::remove_file(file).map_err(|error| error.to_string())?;
    reload()?;
    Ok("Vanish no longer runs in the background. Its data stays.".to_owned())
}

/// One word of a command line in a unit, where `%` and `$` have a meaning of their own.
fn quoted(text: &str) -> String {
    let text = text.replace('%', "%%").replace('$', "$$");
    if text.contains([' ', '\t', '"', '\'', '\\', ';']) {
        format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\""))
    } else {
        text
    }
}

fn unit(program: &Path, base_dir: Option<&Path>, port: u16) -> Result<String, String> {
    let plain = |path: &Path| {
        let text = path
            .to_str()
            .filter(|text| !text.contains(char::is_control));
        let text = text.map(str::to_owned);
        text.ok_or_else(|| format!("systemd cannot use the path {}.", path.display()))
    };
    let program = plain(program)?;
    // systemd refuses such a program even in quotes, and takes no `$$` there.
    if program.contains(['"', '\'', '\\', '$']) {
        return Err(format!("systemd cannot start a program at {program}."));
    }
    let mut command = format!("{} serve --port {port}", quoted(&program));
    if let Some(folder) = base_dir {
        command.push_str(" --base-dir ");
        command.push_str(&quoted(&plain(folder)?));
    }
    // A server that ended in order was asked to, such as by the app before an update.
    // The agents run beside the server in scopes of their own. When memory runs out the system ends
    // them first, and the weights leave the server its share of the processor.
    Ok(format!(
        "[Unit]
Description=Vanish
StartLimitIntervalSec=300
StartLimitBurst=5

[Service]
WorkingDirectory=%h
ExecStart={command}
KillMode=mixed
OOMPolicy=continue
Restart=on-failure
RestartSec=5
CPUWeight=1000
IOWeight=1000
MemoryLow=256M
OOMScoreAdjust=100

[Install]
WantedBy=default.target
"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_reach_the_server_as_they_are() {
        let text = unit(
            Path::new("/home/a b/50%/vanish"),
            Some(Path::new("/srv/it's $HOME")),
            8264,
        );
        let text = text.unwrap();
        let line = "ExecStart=\"/home/a b/50%%/vanish\" serve --port 8264 --base-dir \"/srv/it's $$HOME\"\n";
        assert!(text.contains(line), "{text}");
        assert!(unit(Path::new("/home/it's/vanish"), None, 1).is_err());
        assert!(unit(Path::new("/home/x\nUser=root/vanish"), None, 1).is_err());
    }
}
