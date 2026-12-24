//! What the tools panel shows and changes on a device.

use std::time::Duration;

use tokio::join;
use vanish_contracts::{
    DeviceAction, DeviceActionInput, DeviceAppearance, DeviceDetail, DeviceError,
    DeviceErrorReason as Reason, DeviceKind, DeviceOrientation, DevicePermission,
    DevicePermissionDecision, DeviceTextSize,
};
use vanish_device_wire::Size;

use crate::adb::{AdbError, quoted};
use crate::error::{failed, problem, with_details};
use crate::service::{Devices, Target};

const ANIMATIONS: [&str; 3] = [
    "animator_duration_scale",
    "transition_animation_scale",
    "window_animation_scale",
];

impl Devices {
    /// How the settings of a device stand now.
    pub async fn detail(&self, device: &str) -> Result<DeviceDetail, DeviceError> {
        let target = self.ready(device).await?;
        Ok(detail(&target).await)
    }

    /// Changes one thing and reads the settings again.
    pub async fn action(&self, input: &DeviceActionInput) -> Result<DeviceDetail, DeviceError> {
        let target = self.ready(&input.device_id).await?;
        act(&target, &input.action).await?;
        Ok(detail(&target).await)
    }
}

async fn detail(target: &Target) -> DeviceDetail {
    // One that does not answer is left out; each has its own way to fail on some phone.
    let read = async |command: &str| target.shell(command).await.ok();
    let (night, scale, motion, wifi, focus) = join!(
        read("cmd uimode night"),
        read("settings get system font_scale"),
        read("settings get global animator_duration_scale"),
        read("settings get global wifi_on"),
        in_front(target),
    );
    let number = |text: &str| text.trim().parse::<f64>().ok();
    DeviceDetail {
        device_id: target.id.clone(),
        appearance: night.map(|text| {
            if text.contains("yes") {
                DeviceAppearance::Dark
            } else {
                DeviceAppearance::Light
            }
        }),
        // Never changed, it is "null".
        text_size: scale.map(|text| text_size(number(&text).unwrap_or(1.0))),
        reduce_motion: motion.map(|text| number(&text) == Some(0.0)),
        network: wifi.map(|text| text.trim() != "0"),
        foreground_app: focus,
    }
}

async fn in_front(target: &Target) -> Option<String> {
    let command = "dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'";
    foreground_app(&target.shell(command).await.ok()?)
}

fn text_size(scale: f64) -> DeviceTextSize {
    match scale {
        ..=0.9 => DeviceTextSize::Small,
        1.25.. => DeviceTextSize::ExtraLarge,
        1.1.. => DeviceTextSize::Large,
        _ => DeviceTextSize::Default,
    }
}

/// The package in "mCurrentFocus=Window{1a2b u0 com.android.settings/com.android…}".
fn foreground_app(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (_, window) = line.split_once('{')?;
        let mut words = window.split_whitespace().skip_while(|word| {
            !word
                .strip_prefix('u')
                .is_some_and(|user| user.parse::<u32>().is_ok())
        });
        words.next()?;
        let (app, _) = words.next()?.split_once('/')?;
        Some(app.to_owned())
    })
}

impl Target {
    pub(crate) async fn shell(&self, command: &str) -> Result<String, AdbError> {
        self.adb.text(&self.serial, command).await
    }

    /// Runs commands that all have to succeed. `what` completes "Could not".
    async fn all(&self, what: &str, commands: &[String]) -> Result<(), DeviceError> {
        for command in commands {
            self.shell(command)
                .await
                .map_err(|error| failed(what, &error))?;
        }
        Ok(())
    }
}

pub(crate) async fn act(target: &Target, action: &DeviceAction) -> Result<(), DeviceError> {
    match action {
        DeviceAction::SetAppearance { value } => {
            let night = match value {
                DeviceAppearance::Dark => "yes",
                DeviceAppearance::Light => "no",
            };
            let command = format!("cmd uimode night {night}");
            target.all("change the appearance", &[command]).await
        }
        DeviceAction::SetTextSize { value } => {
            let scale = match value {
                DeviceTextSize::Small => "0.85",
                DeviceTextSize::Default => "1.0",
                DeviceTextSize::Large => "1.15",
                DeviceTextSize::ExtraLarge => "1.3",
            };
            let command = format!("settings put system font_scale {scale}");
            target.all("change the text size", &[command]).await
        }
        DeviceAction::SetReduceMotion { value } => {
            let scale = if *value { 0 } else { 1 };
            let commands =
                ANIMATIONS.map(|animation| format!("settings put global {animation} {scale}"));
            target.all("change the animations", &commands).await
        }
        DeviceAction::SetNetwork { value } => {
            let to = if *value { "enable" } else { "disable" };
            let commands = ["wifi", "data"].map(|what| format!("svc {what} {to}"));
            target.all("change the network", &commands).await
        }
        DeviceAction::SetOrientation { value } => turn(target, *value).await,
        DeviceAction::SetLocation {
            latitude,
            longitude,
        } => {
            if target.kind != DeviceKind::Emulator {
                return Err(problem(
                    Reason::Unsupported,
                    "Only an emulator can be told where it is.",
                ));
            }
            // The console takes the longitude first.
            let place = [longitude.to_string(), latitude.to_string()];
            let words = ["geo", "fix", place[0].as_str(), place[1].as_str()];
            target
                .adb
                .console(&target.serial, &words)
                .await
                .map_err(|error| failed("set the location", &error))?;
            Ok(())
        }
        DeviceAction::SetPermission {
            app,
            permission,
            decision,
        } => permit(target, app, *permission, *decision).await,
        DeviceAction::OpenUrl { url } => {
            let command = format!("am start -a android.intent.action.VIEW -d {}", quoted(url));
            match target.shell(&command).await {
                // Older versions end with 0 also when no app takes the address.
                Ok(said) | Err(AdbError::Exit { output: said, .. }) if said.contains("Error:") => {
                    Err(with_details(
                        problem(Reason::Failed, "No app on the device opens this address."),
                        &said,
                    ))
                }
                Ok(_) => Ok(()),
                Err(error) => Err(failed("open the address", &error)),
            }
        }
        DeviceAction::LaunchApp { app } => launch(target, app).await,
        DeviceAction::TerminateApp { app } => {
            let command = format!("am force-stop {}", quoted(app));
            target.all("stop the app", &[command]).await
        }
    }
}

pub(crate) async fn launch(target: &Target, app: &str) -> Result<(), DeviceError> {
    let before = in_front(target).await;
    let command = format!(
        "monkey -p {} -c android.intent.category.LAUNCHER 1",
        quoted(app)
    );
    target.shell(&command).await.map_err(|error| {
        let AdbError::Exit { output, .. } = &error else {
            return failed("start the app", &error);
        };
        with_details(
            problem(
                Reason::Failed,
                format!("{app} is not installed or has no screen to start."),
            ),
            output,
        )
    })?;
    // Whoever started it looks at the screen next, and a slow device needs a moment. Another app
    // comes first when this one asks for a permission.
    if before.is_some() && before.as_deref() != Some(app) {
        for _ in 0..20 {
            let now = in_front(target).await;
            if now.is_some() && now != before {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    Ok(())
}

async fn permit(
    target: &Target,
    app: &str,
    permission: DevicePermission,
    decision: DevicePermissionDecision,
) -> Result<(), DeviceError> {
    let names: &[&str] = match permission {
        DevicePermission::Camera => &["CAMERA"],
        DevicePermission::Microphone => &["RECORD_AUDIO"],
        DevicePermission::Photos => &["READ_MEDIA_IMAGES", "READ_EXTERNAL_STORAGE"],
        DevicePermission::Contacts => &["READ_CONTACTS", "WRITE_CONTACTS"],
        DevicePermission::Calendar => &["READ_CALENDAR", "WRITE_CALENDAR"],
        DevicePermission::Location => &["ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION"],
        DevicePermission::Notifications => &["POST_NOTIFICATIONS"],
        DevicePermission::Motion => &["ACTIVITY_RECOGNITION"],
    };
    let decision = decision.as_str();
    let mut refused = None;
    let mut done = false;
    for name in names {
        let command = format!("pm {decision} {} android.permission.{name}", quoted(app));
        match target.shell(&command).await {
            Ok(_) => done = true,
            Err(error) => refused = Some(error),
        }
    }
    match refused {
        // An app asks for some of them only, and older versions do not know the others.
        Some(error) if !done => {
            let message = format!("{app} is not installed or does not ask for this permission.");
            Err(with_details(
                problem(Reason::Failed, message),
                &error.to_string(),
            ))
        }
        _ => Ok(()),
    }
}

/// Which way a device is held, as quarter turns to the left from upright.
fn quarters(orientation: DeviceOrientation) -> usize {
    match orientation {
        DeviceOrientation::Portrait => 0,
        DeviceOrientation::LandscapeLeft => 1,
        DeviceOrientation::PortraitUpsideDown => 2,
        DeviceOrientation::LandscapeRight => 3,
    }
}

async fn turn(target: &Target, orientation: DeviceOrientation) -> Result<(), DeviceError> {
    const WHAT: &str = "turn the device";
    let size = target
        .shell("wm size")
        .await
        .map_err(|error| failed(WHAT, &error))?;
    // Tablets are wide while they are held upright, so everything is a quarter further.
    let wide = usize::from(is_wide(&size)) * 3;
    let quarters = (quarters(orientation) + wide) % 4;
    if target.kind != DeviceKind::Emulator {
        let command = format!("cmd window user-rotation lock {quarters}");
        return target.all(WHAT, &[command]).await;
    }
    // An emulator is held another way, and the apps follow as they would in a hand.
    let free = [
        "settings put system accelerometer_rotation 1".to_owned(),
        "cmd window user-rotation free".to_owned(),
    ];
    target.all(WHAT, &free).await?;
    let gravity = ["0:9.81:0", "9.81:0:0", "0:-9.81:0", "-9.81:0:0"][quarters];
    let words = ["sensor", "set", "acceleration", gravity];
    let told = target.adb.console(&target.serial, &words).await;
    told.map(drop).map_err(|error| failed(WHAT, &error))
}

/// Reads "Physical size: 1080x2400" and "Override size: …", of which the last counts.
fn is_wide(text: &str) -> bool {
    screen_size(text).is_some_and(|(width, height)| width > height)
}

/// The size of the screen in pixels, as it is turned now.
pub(crate) async fn screen(target: &Target) -> Result<Size, DeviceError> {
    let said = target
        // Others than the screen itself are listed too, one of scrcpy even before it.
        .shell("dumpsys window displays | grep -A3 'mDisplayId=0 ' | grep -m1 -o 'cur=[0-9]*x[0-9]*'; wm size")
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

fn screen_size(text: &str) -> Option<(u32, u32)> {
    text.lines().rev().find_map(|line| {
        let (width, height) = line.split_once("size:")?.1.trim().split_once('x')?;
        Some((width.parse().ok()?, height.parse().ok()?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_in_front_is_found() {
        let text = "  mCurrentFocus=null\n  mFocusedApp=ActivityRecord{88c u0 com.android.settings/.Settings t12}\n";
        assert_eq!(
            foreground_app(text).as_deref(),
            Some("com.android.settings")
        );
        let window = "mCurrentFocus=Window{1f u10 org.x.y/org.x.y.Main}";
        assert_eq!(foreground_app(window).as_deref(), Some("org.x.y"));
        assert_eq!(
            foreground_app("mCurrentFocus=Window{1f u0 NotificationShade}"),
            None
        );
    }

    #[test]
    fn the_size_that_was_set_counts() {
        let text = "Physical size: 1080x2400\nOverride size: 2560x1600\n";
        assert_eq!(screen_size(text), Some((2560, 1600)));
        assert!(is_wide(text) && !is_wide("Physical size: 1080x2400"));
        assert_eq!(screen_size(""), None);
    }

    #[test]
    fn text_sizes_of_phones_are_named() {
        let names = [0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 2.0].map(text_size);
        use DeviceTextSize::{Default, ExtraLarge, Large, Small};
        assert_eq!(
            names,
            [Small, Small, Default, Large, Large, ExtraLarge, ExtraLarge]
        );
    }
}
