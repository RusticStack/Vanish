//! A task of the Task Scheduler that starts when this account signs in. An account may make one
//! for itself without an administrator, as long as it runs with the rights and in the session the
//! account has anyway: the agents need its files, its sign-ins and its desktop.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{Service, State};

/// Beside the server. Without a console of its own, because Windows would open a window for it.
const KEEPER: &str = "vanish-service.exe";
/// `schtasks /HRESULT` for a task that is not there.
const NOT_FOUND: u32 = 0x8007_0002;

fn variable(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("Windows does not say what {name} is."))
}

/// All accounts of a computer share the names of tasks.
fn task_name(service: Service<'_>) -> Result<String, String> {
    let user = variable("USERNAME")?;
    Ok(match service.suffix() {
        None => format!("Vanish ({user})"),
        Some(suffix) => format!("Vanish ({user}, {suffix})"),
    })
}

/// What the task was made from. It also says that the service was chosen: asking Windows takes a
/// process and a tenth of a second.
pub(super) fn definition(service: Service<'_>) -> Result<PathBuf, String> {
    Ok(service.0.state_dir().join("service.xml"))
}

fn keeper(service: Service<'_>) -> PathBuf {
    service.0.program.with_file_name(KEEPER)
}

pub(super) fn missing(service: Service<'_>) -> Option<String> {
    let keeper = keeper(service);
    (!keeper.is_file()).then(|| format!("A part of Vanish is missing: {}", keeper.display()))
}

fn schtasks(arguments: &[&str]) -> Result<String, (u32, String)> {
    let folder = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut command = Command::new(Path::new(&folder).join(r"System32\schtasks.exe"));
    command.args(arguments).arg("/HRESULT").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(crate::CREATE_NO_WINDOW);
    }
    let output = command.output().map_err(|error| (0, error.to_string()))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let code = output.status.code().unwrap_or_default().cast_unsigned();
    let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err((
        code,
        format!("The Task Scheduler of Windows refused ({code:#010x}): {said}"),
    ))
}

fn said(refusal: (u32, String)) -> String {
    refusal.1
}

pub(super) fn install(service: Service<'_>) -> Result<(), String> {
    let user = format!(r"{}\{}", variable("USERDOMAIN")?, variable("USERNAME")?);
    let task = task(&keeper(service), &service.0.base_dir, service.0.port, &user)?;
    let file = definition(service)?;
    // The encoding schtasks expects of a file, which is also the one it writes.
    let bytes: Vec<u8> = task
        .encode_utf16()
        .fold(vec![0xff, 0xfe], |mut bytes, unit| {
            bytes.extend(unit.to_le_bytes());
            bytes
        });
    std::fs::write(&file, bytes).map_err(|error| error.to_string())?;
    let (name, path) = (task_name(service)?, file.to_string_lossy().into_owned());
    let made = schtasks(&["/Create", "/XML", &path, "/TN", &name, "/F"]);
    if made.is_err() {
        // Without the task the file would say that the service was chosen.
        drop(std::fs::remove_file(&file));
    }
    made.map(drop).map_err(said)
}

pub(super) fn remove(service: Service<'_>) -> Result<(), String> {
    match schtasks(&["/Delete", "/TN", &task_name(service)?, "/F"]) {
        Ok(_) | Err((NOT_FOUND, _)) => {}
        Err(refusal) => return Err(said(refusal)),
    }
    std::fs::remove_file(definition(service)?).map_err(|error| error.to_string())
}

pub(super) fn start(service: Service<'_>) -> Result<(), String> {
    // It is not started twice: the task ignores that while its program runs.
    schtasks(&["/Run", "/TN", &task_name(service)?])
        .map(drop)
        .map_err(said)
}

pub(super) fn state(service: Service<'_>) -> State {
    let again = "Switch it off and on again to repair it.";
    let asked = task_name(service).and_then(|name| {
        schtasks(&["/Query", "/XML", "/TN", &name]).map_err(|refusal| match refusal {
            (NOT_FOUND, _) => format!("Its task in the Task Scheduler is gone. {again}"),
            refusal => said(refusal),
        })
    });
    match asked {
        // Only the task as a whole can be disabled: its trigger is ours.
        Ok(task) if task.replace('\0', "").contains("<Enabled>false</Enabled>") => State::Broken(
            format!("Its task is disabled in the Task Scheduler of Windows. {again}"),
        ),
        Ok(_) => State::On,
        Err(error) => State::Broken(error),
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn task(keeper: &Path, base_dir: &Path, port: u16, user: &str) -> Result<String, String> {
    let plain = |path: &Path| {
        let text = path
            .to_str()
            .filter(|text| !text.contains(char::is_control));
        let text = text.map(escaped);
        text.ok_or_else(|| format!("A task cannot use the path {}.", path.display()))
    };
    let (keeper, folder, user) = (plain(keeper)?, plain(base_dir)?, escaped(user));
    // No path holds a quotation mark, but a backslash before the last one would escape it.
    let ends = if folder.ends_with('\\') { "\\" } else { "" };
    // Without the settings on batteries and time Windows would end it on a laptop, and after three
    // days everywhere. Priority 5 is what a program has that a person starts; the usual 7 of a
    // task slows down its disk.
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Runs the server of Vanish while you are signed in. Vanish made this task because you chose it there.</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{keeper}</Command>
      <Arguments>--port {port} --base-dir "{folder}{ends}"</Arguments>
      <WorkingDirectory>{folder}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_reach_the_server_as_they_are() {
        let keeper = Path::new(r"C:\Program Files\A & B\vanish-service.exe");
        let text = task(keeper, Path::new(r"D:\"), 8264, r"PC\someone").unwrap();
        assert!(text.contains(r"<Command>C:\Program Files\A &amp; B\vanish-service.exe</Command>"));
        assert!(
            text.contains(r#"<Arguments>--port 8264 --base-dir "D:\\"</Arguments>"#),
            "{text}"
        );
        assert_eq!(text.matches(r"<UserId>PC\someone</UserId>").count(), 2);
        assert!(task(keeper, Path::new("D:\\a\nb"), 1, "x").is_err());
    }
}
