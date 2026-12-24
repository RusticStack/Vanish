//! The device tools as agents call them. Names, descriptions and schemas are with the MCP server's
//! other tools.
//!
//! Agents see a screen in the size of [`crate::still::seen`], and every position counts in it: the
//! same for screenshots, elements, taps and swipes, however many pixels the device has.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use vanish_contracts::{
    DeviceAction, DeviceElements, DeviceError, DeviceErrorReason as Reason, DeviceState, ThreadId,
};
use vanish_device_wire::{Button, Key, Size};

use crate::act::Act;
use crate::adb::quoted;
use crate::error::{failed, last, problem};
use crate::scrcpy::{button_code, key_code};
use crate::service::{Devices, Target};
use crate::settings::{self, screen_size};
use crate::{elements, still};

/// Large apps are written and checked in minutes.
const INSTALL_WITHIN: Duration = Duration::from_secs(300);
const LOGS_WITHIN: Duration = Duration::from_secs(30);
/// Longer results are put into files by Claude Code, where the model sees only their start.
const MAX_TEXT: usize = 20_000;
const MAX_DETAILS: usize = 800;
const MAX_TYPED: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolContent {
    Text(String),
    /// In base64.
    Jpeg(String),
}

/// The answer to a call, in the parts of an MCP result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolAnswer {
    pub content: Vec<ToolContent>,
    pub is_error: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Common {
    device_id: Option<String>,
}

#[derive(Deserialize)]
struct Close {
    #[serde(default)]
    shutdown: bool,
}

#[derive(Deserialize)]
struct Elements {
    filter: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tap {
    x: f64,
    y: f64,
    hold_ms: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Swipe {
    from_x: f64,
    from_y: f64,
    to_x: f64,
    to_y: f64,
    duration_ms: Option<u32>,
}

#[derive(Deserialize)]
struct Type {
    text: String,
    #[serde(default)]
    submit: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Pressed {
    Button(Button),
    Key(Key),
}

#[derive(Deserialize)]
struct Press {
    key: Pressed,
    times: Option<usize>,
}

#[derive(Deserialize)]
struct Install {
    path: PathBuf,
}

#[derive(Deserialize)]
struct Launch {
    app: String,
    #[serde(default)]
    restart: bool,
}

#[derive(Deserialize)]
struct Logs {
    app: Option<String>,
    lines: Option<u32>,
    level: Option<Level>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Level {
    Verbose,
    Debug,
    Info,
    Warning,
    Error,
}

fn invalid(message: impl Into<String>) -> DeviceError {
    problem(Reason::Unsupported, message)
}

fn read<T: DeserializeOwned>(input: &Value) -> Result<T, DeviceError> {
    T::deserialize(input).map_err(|error| invalid(format!("Invalid input: {error}.")))
}

fn text(text: impl Into<String>) -> Vec<ToolContent> {
    vec![ToolContent::Text(text.into())]
}

impl Devices {
    /// Answers a call of one of the device tools for the agent of a chat.
    pub async fn tool(&self, chat: &ThreadId, tool: &str, input: &Value) -> ToolAnswer {
        match self.answer(chat, tool, input).await {
            Ok(content) => ToolAnswer {
                content,
                is_error: false,
            },
            Err(error) => {
                let mut message = error.message;
                if let Some(details) = &error.details {
                    message.push('\n');
                    message.push_str(last(details, MAX_DETAILS));
                }
                ToolAnswer {
                    content: text(message),
                    is_error: true,
                }
            }
        }
    }

    async fn answer(
        &self,
        chat: &ThreadId,
        tool: &str,
        input: &Value,
    ) -> Result<Vec<ToolContent>, DeviceError> {
        let common: Common = read(input)?;
        match tool {
            "device_list" => return self.list_tool(chat).await.map(text),
            "device_open" => return self.open_tool(chat, common.device_id).await.map(text),
            _ => {}
        }
        let device = common
            .device_id
            .or_else(|| self.opened(chat))
            .ok_or_else(|| invalid("No device is open in this chat. Call device_open first."))?;
        if tool == "device_close" {
            return self
                .close_tool(chat, &device, &read(input)?)
                .await
                .map(text);
        }
        let target = self.started_up(&device).await?;
        match tool {
            "device_screenshot" => {
                let shot = self.shot(&target).await?;
                let Size { width, height } = shot.size;
                Ok(vec![
                    ToolContent::Text(format!(
                        "{width} × {height}. Positions for the other device tools count in this picture."
                    )),
                    ToolContent::Jpeg(STANDARD.encode(shot.jpeg)),
                ])
            }
            "device_elements" => {
                let input: Elements = read(input)?;
                let found = elements::read(&target).await?;
                Ok(text(listed(&found, input.filter.as_deref())))
            }
            "device_tap" => tap(&target, &read(input)?).await.map(text),
            "device_swipe" => swipe(&target, &read(input)?).await.map(text),
            "device_type" => self.type_tool(&target, read(input)?).await.map(text),
            "device_press" => press(&target, &read(input)?).await.map(text),
            "device_install" => install(&target, &read(input)?).await.map(text),
            "device_launch" => launch(&target, &read(input)?).await.map(text),
            "device_logs" => logs(&target, &read(input)?).await.map(text),
            _ => Err(invalid(format!("Tool '{tool}' not found"))),
        }
    }

    async fn list_tool(&self, chat: &ThreadId) -> Result<String, DeviceError> {
        let state = self.list().await?;
        let devices: Vec<Value> = state
            .devices
            .iter()
            .map(|device| {
                let mut sessions = state.sessions.iter();
                let open = sessions.any(|one| one.thread_id == *chat && one.device_id == device.id);
                let mut listed = json!({
                    "deviceId": device.id,
                    "name": device.name,
                    "kind": device.kind,
                    "state": device.state,
                    "openInThisChat": open,
                });
                if let Some(version) = &device.version {
                    listed["version"] = version.as_str().into();
                }
                if let Some(serial) = &device.serial {
                    listed["adbSerial"] = serial.as_str().into();
                }
                listed
            })
            .collect();
        let mut answer = json!({ "devices": devices });
        if let Some(problem) = &state.problem {
            answer["problem"] = problem.message.as_str().into();
        } else if devices.is_empty() {
            answer["problem"] = "There is no Android virtual device and no phone is connected. The user can create a virtual device in Android Studio's Device Manager.".into();
        }
        Ok(answer.to_string())
    }

    async fn open_tool(
        &self,
        chat: &ThreadId,
        device: Option<String>,
    ) -> Result<String, DeviceError> {
        let device = match device.or_else(|| self.opened(chat)) {
            Some(device) => device,
            None => {
                let state = self.list().await?;
                let ready = state
                    .devices
                    .iter()
                    .find(|device| device.state == DeviceState::Ready);
                match (ready.or(state.devices.first()), &state.problem) {
                    (Some(device), _) => device.id.clone(),
                    (None, Some(problem)) => return Err(problem.clone()),
                    (None, None) => {
                        return Err(problem(
                            Reason::NotFound,
                            "There is no Android virtual device and no phone is connected. Ask the user to create a virtual device in Android Studio's Device Manager.",
                        ));
                    }
                }
            }
        };
        let session = self.open(chat.clone(), &device, true).await?;
        let target = self.started_up(&session.device_id).await?;
        let size = still::seen(screen(&target).await?);
        let state = self.subscribe().borrow().clone();
        let mut sessions = state.sessions.iter();
        let shared = sessions.any(|one| one.device_id == target.id && one.thread_id != *chat);
        let mut answer = json!({
            "deviceId": target.id,
            "adbSerial": target.serial,
            "width": size.width,
            "height": size.height,
        });
        if shared {
            answer["note"] = "Another chat has this device open too.".into();
        }
        Ok(answer.to_string())
    }

    async fn close_tool(
        &self,
        chat: &ThreadId,
        device: &str,
        input: &Close,
    ) -> Result<String, DeviceError> {
        self.close(chat, device);
        if input.shutdown {
            self.shutdown(device).await?;
            return Ok("The device is off.".to_owned());
        }
        Ok("The device is closed in this chat and still on.".to_owned())
    }

    async fn type_tool(&self, target: &Target, input: Type) -> Result<String, DeviceError> {
        if input.text.len() > MAX_TYPED {
            return Err(invalid(format!("Type at most {MAX_TYPED} bytes at once.")));
        }
        let mut acts = Vec::new();
        if !input.text.is_empty() {
            acts.push(Act::Text(input.text));
        }
        if input.submit {
            acts.push(Act::Key {
                key: Key::Enter,
                shift: false,
            });
        }
        if self.screen(&target.id).perform(acts).await {
            Ok("Typed.".to_owned())
        } else {
            Err(problem(Reason::Failed, "The device did not take the text."))
        }
    }
}

/// The size of the screen in pixels, as it is turned now.
async fn screen(target: &Target) -> Result<Size, DeviceError> {
    let said = target
        .shell("dumpsys window displays | grep -m1 -o 'cur=[0-9]*x[0-9]*'; wm size")
        .await
        .map_err(|error| failed("read the size of the screen", &error))?;
    let now = said.lines().find_map(|line| {
        let (width, height) = line.strip_prefix("cur=")?.split_once('x')?;
        Some((width.parse().ok()?, height.trim().parse().ok()?))
    });
    let (width, height) = now.or_else(|| screen_size(&said)).ok_or_else(|| {
        problem(
            Reason::Failed,
            "The device does not tell the size of its screen.",
        )
    })?;
    Ok(Size { width, height })
}

/// Turns positions of the picture into pixels of the screen.
async fn pixels<const N: usize>(
    target: &Target,
    positions: [(f64, f64); N],
) -> Result<[(u32, u32); N], DeviceError> {
    let screen = screen(target).await?;
    let seen = still::seen(screen);
    let inside = |(x, y): &(f64, f64)| {
        (0.0..=f64::from(seen.width)).contains(x) && (0.0..=f64::from(seen.height)).contains(y)
    };
    if !positions.iter().all(inside) {
        return Err(invalid(format!(
            "The screen is {} × {} now. Positions count in the picture of device_screenshot.",
            seen.width, seen.height
        )));
    }
    let pixel = |part: f64, seen: u32, all: u32| {
        let pixel = part * f64::from(all) / f64::from(seen.max(1));
        (pixel as u32).min(all.saturating_sub(1))
    };
    Ok(positions.map(|(x, y)| {
        (
            pixel(x, seen.width, screen.width),
            pixel(y, seen.height, screen.height),
        )
    }))
}

async fn input(target: &Target, what: &str, command: &str) -> Result<(), DeviceError> {
    let done = target.shell(&format!("input {command}")).await;
    done.map(drop).map_err(|error| failed(what, &error))
}

async fn tap(target: &Target, tap: &Tap) -> Result<String, DeviceError> {
    let [(x, y)] = pixels(target, [(tap.x, tap.y)]).await?;
    let command = match tap.hold_ms {
        Some(time) => format!("swipe {x} {y} {x} {y} {}", time.clamp(1, 10_000)),
        None => format!("tap {x} {y}"),
    };
    input(target, "tap", &command).await?;
    Ok("Tapped.".to_owned())
}

async fn swipe(target: &Target, swipe: &Swipe) -> Result<String, DeviceError> {
    let positions = [(swipe.from_x, swipe.from_y), (swipe.to_x, swipe.to_y)];
    let [(x, y), (to_x, to_y)] = pixels(target, positions).await?;
    let time = swipe.duration_ms.unwrap_or(300).clamp(50, 10_000);
    let command = format!("swipe {x} {y} {to_x} {to_y} {time}");
    input(target, "swipe", &command).await?;
    Ok("Swiped.".to_owned())
}

async fn press(target: &Target, press: &Press) -> Result<String, DeviceError> {
    let (code, meta) = match press.key {
        Pressed::Button(button) => (button_code(button), 0),
        Pressed::Key(key) => key_code(key),
    };
    let times = press.times.unwrap_or(1).clamp(1, 100);
    let command = if meta == 0 {
        format!("keyevent{}", format!(" {code}").repeat(times))
    } else {
        format!("keycombination 113 {code}")
    };
    input(target, "press the key", &command).await?;
    Ok("Pressed.".to_owned())
}

async fn install(target: &Target, input: &Install) -> Result<String, DeviceError> {
    let path = &input.path;
    let is_apk = path
        .extension()
        .is_some_and(|end| end.eq_ignore_ascii_case("apk"));
    if !path.is_absolute() || !is_apk {
        return Err(invalid(
            "Pass the absolute path of an .apk file on this computer.",
        ));
    }
    if !tokio::fs::try_exists(path).await.unwrap_or(false) {
        return Err(invalid(format!("There is no file {}.", path.display())));
    }
    target
        .adb
        .install(&target.serial, path, INSTALL_WITHIN)
        .await
        .map_err(|error| failed("install the app", &error))?;
    Ok("Installed. Start it with device_launch.".to_owned())
}

async fn launch(target: &Target, input: &Launch) -> Result<String, DeviceError> {
    if input.restart {
        let app = input.app.clone();
        settings::act(target, &DeviceAction::TerminateApp { app }).await?;
    }
    settings::launch(target, &input.app).await?;
    Ok(format!("Started {}.", input.app))
}

async fn logs(target: &Target, input: &Logs) -> Result<String, DeviceError> {
    let lines = input.lines.unwrap_or(100).clamp(1, 1000);
    let level = match input.level {
        None | Some(Level::Verbose) => "V",
        Some(Level::Debug) => "D",
        Some(Level::Info) => "I",
        Some(Level::Warning) => "W",
        Some(Level::Error) => "E",
    };
    let logcat = format!("logcat -d -v time '*:{level}'");
    let command = match &input.app {
        Some(app) => format!(
            "id=$(pidof -s {}) || exit 9; {logcat} --pid=$id | tail -n {lines}",
            quoted(app)
        ),
        None => format!("{logcat} | tail -n {lines}"),
    };
    let output = target
        .adb
        .run_within(&target.serial, &command, LOGS_WITHIN)
        .await
        .map_err(|error| failed("read the logs", &error))?;
    if let (9, Some(app)) = (output.code, &input.app) {
        return Err(problem(Reason::Failed, format!("{app} does not run.")));
    }
    let logs = output
        .success()
        .map_err(|error| failed("read the logs", &error))?;
    let logs = logs.trim();
    if logs.is_empty() {
        return Ok("There are no such log lines.".to_owned());
    }
    let shown = last(logs, MAX_TEXT);
    let cut = shown.len() < logs.len();
    Ok(format!("{}{shown}", if cut { "…" } else { "" }))
}

/// One line for each element: where to tap, what it is, what it says, its id and what it does.
fn listed(found: &DeviceElements, filter: Option<&str>) -> String {
    let side = |length: i32| u32::try_from(length).unwrap_or(0);
    let screen = Size {
        width: side(found.width),
        height: side(found.height),
    };
    let seen = still::seen(screen);
    let place = |middle: i32, seen: u32, all: i32| {
        i64::from(middle) * i64::from(seen) / i64::from(all.max(1))
    };
    let filter = filter.map(str::to_lowercase);
    let mut text = format!(
        "Screen {} × {}. Each line: x,y of its middle, kind, text, #id, traits.",
        seen.width, seen.height
    );
    let mut cut = found.cut;
    for element in &found.elements {
        let [left, top, width, height] = element.bounds;
        let mut line = format!(
            "\n{},{} {}",
            place(left + width / 2, seen.width, found.width),
            place(top + height / 2, seen.height, found.height),
            element.kind
        );
        if let Some(label) = &element.label {
            line.push(' ');
            line.push_str(&Value::from(label.as_str()).to_string());
        }
        // Writing to a string cannot fail.
        if let Some(id) = &element.id {
            let _ = write!(line, " #{id}");
        }
        if !element.traits.is_empty() {
            let _ = write!(line, " {}", element.traits.join(","));
        }
        if filter
            .as_ref()
            .is_some_and(|filter| !line.to_lowercase().contains(filter))
        {
            continue;
        }
        if text.len() + line.len() > MAX_TEXT {
            cut = true;
            break;
        }
        text.push_str(&line);
    }
    if cut {
        text.push_str("\n… There are more. Pass a filter.");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanish_contracts::DeviceElement;

    #[test]
    fn elements_are_placed_in_the_picture() {
        let element = |label: &str, bounds| DeviceElement {
            kind: "Button".to_owned(),
            label: Some(label.to_owned()),
            id: Some("save".to_owned()),
            bounds,
            traits: vec!["clickable".to_owned(), "focused".to_owned()],
        };
        let found = DeviceElements {
            width: 1080,
            height: 2400,
            elements: vec![
                element("Save \"it\"", [40, 100, 200, 100]),
                element("Close", [880, 2300, 200, 100]),
            ],
            cut: false,
        };
        let text = listed(&found, None);
        let lines: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(
            lines,
            [
                r##"70,75 Button "Save \"it\"" #save clickable,focused"##,
                r##"490,1175 Button "Close" #save clickable,focused"##,
            ]
        );
        assert_eq!(listed(&found, Some("close")).lines().count(), 2);
    }
}
