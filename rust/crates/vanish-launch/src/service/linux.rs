//! A unit of the account's systemd. It runs from the start of the computer on, also before the
//! first login and after the last.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use super::{FOLDER_TAKEN, Service, State};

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

fn unit_name(service: Service<'_>) -> String {
    match service.suffix() {
        None => "vanish.service".to_owned(),
        Some(suffix) => format!("vanish-{suffix}.service"),
    }
}

/// The unit's file. It also says that the service was chosen.
pub(super) fn definition(service: Service<'_>) -> Result<PathBuf, String> {
    let set = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let config = set.filter(|folder| folder.is_absolute()).or_else(|| {
        let home = std::env::home_dir()?;
        Some(home.join(".config"))
    });
    let config = config.ok_or("This account has no home folder.")?;
    Ok(config.join("systemd/user").join(unit_name(service)))
}

pub(super) fn missing(_: Service<'_>) -> Option<String> {
    // The test systemd itself recommends (sd_booted).
    let runs = Path::new("/run/systemd/system").is_dir();
    (!runs).then(|| "Vanish can only run in the background of a computer with systemd.".to_owned())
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

pub(super) fn install(service: Service<'_>) -> Result<(), String> {
    if std::env::var_os("SUDO_USER").is_some() && rustix::process::getuid().is_root() {
        return Err("Run this without sudo, as the account whose agents Vanish runs.".to_owned());
    }
    let absolute = |path: &Path| std::path::absolute(path).map_err(|error| error.to_string());
    let program = absolute(&service.0.program)?;
    let unit = unit(&program, &absolute(&service.0.base_dir)?, service.0.port)?;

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

    let file = definition(service)?;
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    // systemd ignores files that end otherwise.
    let new = file.with_extension("new");
    std::fs::write(&new, unit)
        .and_then(|()| std::fs::rename(&new, &file))
        .map_err(|error| error.to_string())?;
    reload()?;
    systemctl(&["enable", &unit_name(service)]).map(drop)
}

fn reload() -> Result<(), String> {
    systemctl(&["daemon-reload"])?;
    // Without it that watch comes back with the next start of the computer.
    drop(asked("/bin/sh", &["-c", RESTORE_OOMD_WATCH]));
    Ok(())
}

pub(super) fn start(service: Service<'_>) -> Result<(), String> {
    let name = unit_name(service);
    // After five quick failures systemd refuses until this.
    drop(systemctl(&["reset-failed", &name]));
    systemctl(&["start", &name]).map(drop)
}

pub(super) fn state(service: Service<'_>) -> State {
    let name = unit_name(service);
    // Both print what they found and fail for everything but the good state.
    let word = |question: &str| systemctl(&[question, &name]).unwrap_or_else(|word| word);
    let enabled = word("is-enabled");
    if enabled != "enabled" {
        return State::Broken(format!(
            "systemd does not start it with this computer ({enabled}). Switch it off and on again to repair it."
        ));
    }
    if word("is-failed") == "failed" {
        return State::Broken(format!(
            "The server ended with an error several times. `journalctl --user -u {name}` tells why."
        ));
    }
    if !stays_after_logout(&rustix::process::getuid().as_raw().to_string()) {
        return State::Broken(
            "It ends when this account logs out. Switch it off and on again to repair it."
                .to_owned(),
        );
    }
    State::On
}

pub(super) fn remove(service: Service<'_>) -> Result<(), String> {
    // Without `--now`: the agents of a server that runs go on.
    systemctl(&["disable", &unit_name(service)])?;
    std::fs::remove_file(definition(service)?).map_err(|error| error.to_string())?;
    reload()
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

fn unit(program: &Path, base_dir: &Path, port: u16) -> Result<String, String> {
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
    let command = format!(
        "{} serve --service --port {port} --base-dir {}",
        quoted(&program),
        quoted(&plain(base_dir)?)
    );
    // A server that ended in order was asked to, such as by the app before an update, and one
    // that found another in its folder is not needed.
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
SuccessExitStatus={FOLDER_TAKEN}
RestartPreventExitStatus={FOLDER_TAKEN}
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
            Path::new("/srv/it's $HOME"),
            8264,
        );
        let text = text.unwrap();
        let line = "ExecStart=\"/home/a b/50%%/vanish\" serve --service --port 8264 --base-dir \"/srv/it's $$HOME\"\n";
        assert!(text.contains(line), "{text}");
        let folder = Path::new("/srv");
        assert!(unit(Path::new("/home/it's/vanish"), folder, 1).is_err());
        assert!(unit(Path::new("/home/x\nUser=root/vanish"), folder, 1).is_err());
    }
}
