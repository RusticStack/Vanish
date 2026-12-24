//! Emulators: started without a window, and found again through the files they leave for tools.

mod control;
mod input;
pub(crate) mod turns;

use std::fs::File;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};

use tokio::process::{Child, Command};
use vanish_contracts::{DeviceError, DeviceErrorReason as Reason};

use crate::avd::Ini;
use crate::error::{problem, with_details};
use crate::sdk::{self, Sdk, Variables};

pub(crate) use control::{Control, ControlError, Frame, Pictures};
pub(crate) use input::Input;

/// The console ports an emulator takes by itself, and more: adb learns of any from the emulator.
const PORTS: std::ops::Range<u16> = 5554..5682;

/// Where an emulator takes commands beside adb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub(crate) port: u16,
    pub(crate) token: Option<String>,
}

/// Where running emulators describe themselves.
pub(crate) fn running_folder(variables: Variables) -> Option<PathBuf> {
    let base = if cfg!(windows) {
        sdk::folder(variables, "LOCALAPPDATA")?.join("Temp")
    } else {
        sdk::folder(variables, "XDG_RUNTIME_DIR").or_else(user_runtime)?
    };
    Some(base.join("avd").join("running"))
}

/// What a service without a login session has to look up itself.
#[cfg(unix)]
fn user_runtime() -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt as _;
    let user = std::fs::metadata("/proc/self").ok()?.uid();
    Some(PathBuf::from(format!("/run/user/{user}")))
}

#[cfg(not(unix))]
fn user_runtime() -> Option<PathBuf> {
    None
}

/// The console port in a serial number like "emulator-5554".
pub(crate) fn console_port(serial: &str) -> Option<u16> {
    serial.strip_prefix("emulator-")?.parse().ok()
}

/// What the emulator with this console port wrote about itself.
fn about(folder: &Path, console: u16) -> Option<Ini> {
    let console = console.to_string();
    // One that crashed leaves its file: the newest is the one that runs.
    let (_, about) = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|end| end == "ini"))
        .filter_map(|entry| {
            let written = entry.metadata().ok()?.modified().ok()?;
            Some((written, Ini::read(&entry.path())?))
        })
        .filter(|(_, about)| about.get("port.serial") == Some(&console))
        .max_by_key(|(written, _)| *written)?;
    Some(about)
}

/// The virtual device a running emulator shows.
pub(crate) fn avd(folder: &Path, console: u16) -> Option<String> {
    about(folder, console)?.get("avd.id").map(str::to_owned)
}

/// The control interface of a running emulator. None when it was started without one, or with one
/// that only Android Studio may use.
pub(crate) fn endpoint(folder: &Path, console: u16) -> Option<Endpoint> {
    let about = about(folder, console)?;
    if about.get("grpc.jwks").is_some() && about.get("grpc.token").is_none() {
        return None;
    }
    Some(Endpoint {
        port: about.get("grpc.port")?.parse().ok()?,
        token: about.get("grpc.token").map(str::to_owned),
    })
}

/// A port nobody listens on now.
fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port())
}

fn free_console(taken: &[u16]) -> Option<u16> {
    let free = |port| TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok();
    PORTS
        .step_by(2)
        .find(|port| !taken.contains(port) && free(*port) && free(port + 1))
}

/// An emulator that was started here and goes on when the server ends.
pub(crate) struct Started {
    pub(crate) serial: String,
    child: Child,
    log: PathBuf,
}

/// What to start.
pub(crate) struct Start<'a> {
    pub(crate) sdk: &'a Sdk,
    pub(crate) avd: &'a str,
    /// Console ports of emulators that run.
    pub(crate) taken: &'a [u16],
    /// Where its output goes.
    pub(crate) logs: &'a Path,
    pub(crate) adb_port: Option<u16>,
}

impl Start<'_> {
    pub(crate) fn run(&self) -> Result<Started, DeviceError> {
        let program = self.sdk.emulator.as_deref().ok_or_else(|| {
            problem(
                Reason::MissingTools,
                "The Android Emulator is missing. Install it in Android Studio's SDK Manager.",
            )
        })?;
        let console = free_console(self.taken).ok_or_else(|| {
            problem(
                Reason::DidNotStart,
                "Too many emulators run at the same time.",
            )
        })?;
        let failed = |error: std::io::Error| {
            with_details(
                problem(Reason::DidNotStart, "The emulator could not be started."),
                &error.to_string(),
            )
        };
        let log = self.logs.join(format!("emulator-{console}.log"));
        std::fs::create_dir_all(self.logs).map_err(failed)?;
        // A file and not a pipe: writing to a pipe whose reader is gone would end the emulator.
        let output = File::create(&log).map_err(failed)?;
        let control = free_port().map_err(failed)?;
        let mut command = Command::new(program);
        command
            .args(["-avd", self.avd, "-port", &console.to_string()])
            .args(["-no-window", "-no-audio", "-no-boot-anim"])
            // From a saved state it is there sooner, but often without its sensors or with a black
            // screen, and it saves that again.
            .arg("-no-snapshot-load")
            // Without a port of its own it neither has the interface nor says that it runs.
            .args(["-grpc", &control.to_string(), "-grpc-use-token"])
            .stdin(Stdio::null())
            .stdout(output.try_clone().map_err(failed)?)
            .stderr(output)
            .kill_on_drop(false);
        if has_graphics() {
            // Without a window it would draw with the processor.
            command.args(["-gpu", "host"]);
        }
        if let Some(root) = &self.sdk.root {
            command
                .env("ANDROID_HOME", root)
                .env("ANDROID_SDK_ROOT", root);
        }
        if let Some(port) = self.adb_port {
            command.env("ANDROID_ADB_SERVER_PORT", port.to_string());
        }
        apart(&mut command);
        let child = command.spawn().map_err(failed)?;
        tracing::info!(avd = self.avd, console, "started an emulator");
        Ok(Started {
            serial: format!("emulator-{console}"),
            child,
            log,
        })
    }
}

/// Whether there is a desktop, and so a driver for the graphics card.
fn has_graphics() -> bool {
    cfg!(windows)
        || ["WAYLAND_DISPLAY", "DISPLAY"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// Lets the emulator outlive the server.
fn apart(command: &mut Command) {
    #[cfg(windows)]
    {
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    command.process_group(0);
}

impl Started {
    /// Ends when the emulator does.
    pub(crate) async fn ended(&mut self) -> Option<ExitStatus> {
        self.child.wait().await.ok()
    }

    pub(crate) async fn kill(&mut self) {
        if let Err(error) = self.child.kill().await {
            tracing::debug!(%error, "an emulator that did not start was gone already");
        }
    }

    /// Why it did not start, from what it said.
    pub(crate) fn failure(&self, message: &str) -> DeviceError {
        let said = std::fs::read(&self.log).unwrap_or_default();
        explain(message, &String::from_utf8_lossy(&said))
    }
}

fn explain(message: &str, said: &str) -> DeviceError {
    let said = plain(said);
    let has = |words: &[&str]| {
        let said = said.to_lowercase();
        words.iter().any(|word| said.contains(word))
    };
    let reason = if has(&["not enough disk space", "not enough space", "no space left"]) {
        "There is not enough free disk space for it."
    } else if has(&["running multiple emulators with the same avd"]) {
        "It runs already, in a way adb does not see. Close it and try again."
    } else if has(&[
        "hardware acceleration",
        "/dev/kvm",
        "hypervisor driver is not installed",
        "requires hardware",
    ]) {
        "Virtualization is not available on this computer. Turn it on in the BIOS and, on Windows, \
         turn on the Windows Hypervisor Platform."
    } else if has(&[
        "cannot find avd system path",
        "missing system image",
        "broken avd",
    ]) {
        "Its system image is missing. Install it again in Android Studio's Device Manager."
    } else {
        return with_details(problem(Reason::DidNotStart, message), &said);
    };
    with_details(
        problem(Reason::DidNotStart, format!("{message} {reason}")),
        &said,
    )
}

/// Without the color codes the emulator writes into files too.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("\x1b[") {
        plain.push_str(before);
        rest = after
            .find(|letter: char| letter.is_ascii_alphabetic())
            .map_or("", |end| &after[end + 1..]);
    }
    plain.push_str(rest);
    plain
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_file_of_an_emulator_counts() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str, age: u64| {
            let path = folder.path().join(name);
            std::fs::write(&path, text).unwrap();
            let at = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        write(
            "pid_1.ini",
            "port.serial=5554\ngrpc.port=1\ngrpc.token=old",
            60,
        );
        write(
            "pid_2.ini",
            "port.serial=5554\ngrpc.port=2\ngrpc.token=new=",
            1,
        );
        write(
            "pid_3.ini",
            "port.serial=5556\ngrpc.port=3\ngrpc.jwks=C:\\x",
            1,
        );
        write("pid_4.ini", "port.serial=5558\navd.id=a", 1);
        let find = |console| endpoint(folder.path(), console);
        assert_eq!(
            find(5554),
            Some(Endpoint {
                port: 2,
                token: Some("new=".to_owned())
            })
        );
        assert_eq!(find(5556), None, "only for Android Studio");
        assert_eq!(find(5558), None);
        assert_eq!(avd(folder.path(), 5558).as_deref(), Some("a"));
        assert_eq!(find(5560), None);
        assert_eq!(console_port("emulator-5554"), Some(5554));
        assert_eq!(console_port("39121FDJH"), None);
    }

    #[test]
    fn a_failed_start_is_explained() {
        let error = explain(
            "Pixel 9 did not start.",
            "\x1b[0;39mERROR | Not enough disk space to run AVD\x1b[0m\n",
        );
        assert_eq!(
            error.message,
            "Pixel 9 did not start. There is not enough free disk space for it."
        );
        assert_eq!(
            error.details.as_deref(),
            Some("ERROR | Not enough disk space to run AVD")
        );
        assert_eq!(explain("It did not start.", "").details, None);
    }
}
