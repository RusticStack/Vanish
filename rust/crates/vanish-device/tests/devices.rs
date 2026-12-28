//! The crate against a fake Android: this program is the tests, and `adb` and `emulator` when it is
//! started under their names.

// Helpers of an integration test are not `#[test]` functions, which clippy.toml exempts.
#![allow(clippy::unwrap_used, clippy::panic)]

mod fake;
mod live;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fake::{Android, Screen};
use serde_json::{Value, json};
use tokio::io::{DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::watch;
use vanish_contracts::{
    DeviceAction, DeviceActionInput, DeviceAppearance, DeviceErrorReason as Reason, DeviceKind,
    DeviceOrientation, DevicePermission, DevicePermissionDecision, DeviceServiceState, DeviceState,
    DeviceTextSize, ThreadId,
};
use vanish_device::{Devices, DevicesOptions, ToolContent};
use vanish_device_wire::{Button, FromServer, FromViewer, Key, Open, Size, TouchPhase};
use vanish_rpc::ws::{self, Compression, Message, Reader, Writer};

fn main() -> ExitCode {
    if let Some(code) = fake::run_if_started_as_one() {
        return code;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()
        .unwrap();
    if let Ok(device) = std::env::var("VANISH_TEST_DEVICE") {
        // Its future is too large for the 1 MB of a main thread on Windows.
        let live = std::thread::Builder::new().stack_size(16 << 20);
        let live = live
            .spawn(move || runtime.block_on(live::run(&device)))
            .unwrap();
        return if live.join().is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    macro_rules! tests {
        ($($name:ident),* $(,)?) => {{
            // How cargo-nextest asks for the tests, and once more for the ignored ones.
            if args.iter().any(|arg| arg == "--list") {
                if !args.iter().any(|arg| arg == "--ignored") {
                    $(println!("{}: test", stringify!($name));)*
                }
                return ExitCode::SUCCESS;
            }
            let wanted = args.iter().find(|arg| !arg.starts_with('-'));
            $(if wanted.is_none_or(|wanted| stringify!($name).contains(wanted.as_str())) {
                let started = Instant::now();
                println!("test {} ...", stringify!($name));
                runtime.block_on(async {
                    let limit = Duration::from_secs(60);
                    tokio::time::timeout(limit, $name()).await.unwrap();
                });
                println!("test {} ... ok ({:?})", stringify!($name), started.elapsed());
            })*
        }};
    }
    tests!(
        does_nothing_while_switched_off,
        says_what_is_missing,
        follows_what_is_connected_without_asking,
        starts_an_emulator_and_turns_it_off,
        explains_an_emulator_that_does_not_start,
        turns_off_an_emulator_that_still_starts,
        shows_and_touches_an_emulator,
        keeps_only_the_newest_picture_for_a_slow_viewer,
        shows_and_touches_a_phone,
        reads_and_changes_settings,
        gives_agents_what_they_ask_for,
        keeps_the_devices_of_each_chat,
    );
    ExitCode::SUCCESS
}

fn chat(id: &str) -> ThreadId {
    ThreadId::new(id).unwrap()
}

async fn on() -> (Android, Devices) {
    let android = Android::new().await;
    let devices = android.service();
    devices.configure(true, true);
    (android, devices)
}

async fn until(
    states: &mut watch::Receiver<Arc<DeviceServiceState>>,
    what: impl Fn(&DeviceServiceState) -> bool,
) -> Arc<DeviceServiceState> {
    let limit = Duration::from_secs(20);
    let found = tokio::time::timeout(limit, async {
        states.wait_for(|now| what(now)).await.unwrap().clone()
    });
    if let Ok(state) = found.await {
        return state;
    }
    panic!("never came to it: {:#?}", states.borrow());
}

fn is(state: &DeviceServiceState, id: &str, wanted: DeviceState) -> bool {
    let mut devices = state.devices.iter();
    devices.any(|device| device.id == id && device.state == wanted)
}

struct Viewer {
    reader: Reader<ReadHalf<DuplexStream>>,
    writer: Writer<WriteHalf<DuplexStream>>,
}

/// A picture's size and its first pixel.
type Picture = (usize, usize, [u8; 3]);

impl Viewer {
    async fn open(devices: &Devices, id: &str, width: u32, height: u32) -> Self {
        let open = Open {
            device_id: id.to_owned(),
            size: Size { width, height },
            paused: false,
        };
        let (near, far) = tokio::io::duplex(1 << 16);
        let devices = devices.clone();
        let query = open.path();
        tokio::spawn(async move {
            let (request, socket) = ws::accept(far, Compression::Off).await.unwrap();
            let open = Open::parse(request.query()).unwrap();
            devices.stream(open, socket, std::future::pending()).await;
        });
        let socket = ws::connect(near, "localhost", &query, &[], Compression::Off)
            .await
            .unwrap();
        let (reader, writer) = socket.split();
        Self { reader, writer }
    }

    async fn send(&mut self, message: &FromViewer) {
        let text = serde_json::to_string(message).unwrap();
        self.writer.push_text(&text, Compression::Off).unwrap();
        self.writer.flush().await.unwrap();
    }

    /// The next picture, which is not acknowledged; the empty message before it is.
    async fn bytes(&mut self) -> Vec<u8> {
        loop {
            match self.reader.next().await.unwrap() {
                Message::Binary(bytes) if bytes.is_empty() => self.send(&FromViewer::Ack).await,
                Message::Binary(bytes) => return bytes.to_vec(),
                Message::Close(reason) => panic!("closed: {reason:?}"),
                _ => {}
            }
        }
    }

    async fn picture(&mut self) -> Picture {
        let bytes = std::io::Cursor::new(self.bytes().await);
        let mut decoder = zune_jpeg::JpegDecoder::new(bytes);
        let pixels = decoder.decode().unwrap();
        let (width, height) = decoder.dimensions().unwrap();
        (width, height, [pixels[0], pixels[1], pixels[2]])
    }

    /// Takes pictures until one is as wanted.
    async fn until(&mut self, wanted: impl Fn(&Picture) -> bool) -> Picture {
        loop {
            let picture = self.picture().await;
            self.send(&FromViewer::Ack).await;
            if wanted(&picture) {
                return picture;
            }
        }
    }

    async fn is_quiet(&mut self, time: Duration) -> bool {
        tokio::time::timeout(time, self.picture()).await.is_err()
    }
}

fn near(color: [u8; 3], wanted: [u8; 3]) -> bool {
    color.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 4)
}

/// What the device was told once `count` commands arrived.
async fn told(android: &Android, count: usize) -> Vec<String> {
    let mut calls = Vec::new();
    let all = async {
        while calls.len() < count {
            calls.extend(android.calls());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let arrived = tokio::time::timeout(Duration::from_secs(10), all).await;
    assert!(arrived.is_ok(), "only {calls:#?}");
    calls
}

async fn does_nothing_while_switched_off() {
    let android = Android::new().await;
    android.plug("PHONE", "device");
    let devices = android.service();
    assert_eq!(devices.list().await.unwrap_err().reason, Reason::Off);
    let opened = devices.open(chat("a"), "PHONE", false).await;
    assert_eq!(opened.unwrap_err().reason, Reason::Off);
    assert_eq!(android.requests(), 0);

    devices.configure(true, false);
    let mut states = devices.subscribe();
    assert_eq!(android.requests(), 0, "not before somebody asks");
    devices.open(chat("a"), "PHONE", false).await.unwrap();
    until(&mut states, |now| is(now, "PHONE", DeviceState::Ready)).await;
    devices.configure(false, false);
    let state = states.borrow_and_update().clone();
    assert!(state.devices.is_empty() && state.sessions.is_empty() && !state.enabled);
}

async fn says_what_is_missing() {
    let (android, devices) = on().await;
    let sdk = android.dir.path().join("sdk");
    std::fs::remove_dir_all(sdk.join("emulator")).unwrap();
    let state = devices.list().await.unwrap();
    assert!(state.tools.adb && !state.tools.emulator && state.problem.is_none());
    assert_eq!(state.tools.sdk.as_deref(), sdk.to_str());

    let nothing = Devices::new(vanish_device::DevicesOptions {
        logs: android.dir.path().join("logs"),
        // A port nobody listens to.
        variables: Box::new(|name| (name == "ANDROID_ADB_SERVER_PORT").then(|| "1".into())),
    });
    nothing.configure(true, false);
    let state = nothing.list().await.unwrap();
    let problem = state.problem.clone().unwrap();
    assert_eq!(problem.reason, Reason::MissingTools);
    assert!(problem.message.starts_with("Android SDK was not found."));
    assert!(state.listed && state.tools == vanish_contracts::DeviceTools::default());
}

async fn follows_what_is_connected_without_asking() {
    let (android, devices) = on().await;
    android.avd("Pixel_9", "Pixel 9");
    android.plug("PHONE", "unauthorized");
    let mut states = devices.subscribe();
    let state = devices.list().await.unwrap();
    let listed: Vec<_> = state
        .devices
        .iter()
        .map(|device| {
            (
                device.id.as_str(),
                device.name.as_str(),
                device.kind,
                device.state,
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (
                "Pixel_9",
                "Pixel 9",
                DeviceKind::Emulator,
                DeviceState::Stopped
            ),
            (
                "PHONE",
                "fake",
                DeviceKind::Phone,
                DeviceState::Unauthorized
            ),
        ]
    );
    android.plug("PHONE", "device");
    let known = |now: &DeviceServiceState| {
        let mut devices = now.devices.iter();
        devices.any(|one| one.version.as_deref() == Some("Android 16") && one.id == "PHONE")
    };
    let state = until(&mut states, known).await;
    assert_eq!(state.devices[1].name, "Fake Phone 1");
    assert_eq!(state.devices[1].state, DeviceState::Ready);

    let asked = android.requests();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(android.requests(), asked, "it is told, it does not ask");

    android.unplug("PHONE");
    until(&mut states, |now| now.devices.len() == 1).await;
    // Nobody wants to know any more: the next change is not read.
    drop(states);
    tokio::time::sleep(Duration::from_millis(100)).await;
    android.plug("PHONE", "device");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(android.requests(), asked);
    assert_eq!(devices.list().await.unwrap().devices.len(), 2);
}

async fn starts_an_emulator_and_turns_it_off() {
    let (android, devices) = on().await;
    android.avd("Pixel_9", "Pixel 9");
    android.boots(false);
    let mut states = devices.subscribe();
    devices.open(chat("a"), "Pixel_9", false).await.unwrap();
    devices.open(chat("b"), "Pixel_9", false).await.unwrap();
    let state = until(&mut states, |now| now.devices[0].serial.is_some()).await;
    assert_eq!(state.devices[0].state, DeviceState::Starting);
    assert_eq!(state.devices.len(), 1, "it is not listed twice");
    android.boots(true);
    let state = until(&mut states, |now| is(now, "Pixel_9", DeviceState::Ready)).await;
    let serial = state.devices[0].serial.clone().unwrap();
    let args = fake::started_with(android.dir.path());
    let port = serial.strip_prefix("emulator-").unwrap();
    assert!(args.starts_with(&format!(
        "-avd Pixel_9 -port {port} -no-window -no-audio -no-boot-anim -no-snapshot-load -grpc "
    )));
    assert!(args.contains("-grpc-use-token"));

    devices.shutdown("Pixel_9").await.unwrap();
    let state = until(&mut states, |now| is(now, "Pixel_9", DeviceState::Stopped)).await;
    assert!(state.sessions.is_empty(), "no chat shows it any more");
    assert_eq!(android.calls(), [format!("console {serial}:kill")]);
    devices.shutdown("Pixel_9").await.unwrap();
}

async fn explains_an_emulator_that_does_not_start() {
    let (android, devices) = on().await;
    android.avd("Pixel_9", "Pixel 9");
    let fail = android.dir.path().join("fail");
    std::fs::write(&fail, "FATAL | Not enough disk space to run AVD 'Pixel_9'").unwrap();
    let mut states = devices.subscribe();
    devices.open(chat("a"), "Pixel_9", false).await.unwrap();
    let state = until(&mut states, |now| now.devices[0].problem.is_some()).await;
    let problem = state.devices[0].problem.clone().unwrap();
    assert_eq!(
        (problem.reason, problem.message.as_str()),
        (
            Reason::DidNotStart,
            "Pixel 9 did not start. There is not enough free disk space for it."
        )
    );
    assert!(problem.details.unwrap().contains("Not enough disk space"));
    assert_eq!(state.devices[0].state, DeviceState::Stopped);
    assert_eq!(state.sessions.len(), 1, "its tab stays and says why");

    std::fs::remove_file(fail).unwrap();
    devices.open(chat("a"), "Pixel_9", false).await.unwrap();
    let state = until(&mut states, |now| is(now, "Pixel_9", DeviceState::Ready)).await;
    assert!(state.devices[0].problem.is_none() && state.sessions.len() == 1);
    devices.shutdown("Pixel_9").await.unwrap();
}

async fn turns_off_an_emulator_that_still_starts() {
    let (android, devices) = on().await;
    android.avd("Pixel_9", "Pixel 9");
    android.boots(false);
    let mut states = devices.subscribe();
    devices.open(chat("a"), "Pixel_9", false).await.unwrap();
    until(&mut states, |now| now.devices[0].serial.is_some()).await;
    devices.shutdown("Pixel_9").await.unwrap();
    let state = until(&mut states, |now| is(now, "Pixel_9", DeviceState::Stopped)).await;
    assert!(state.sessions.is_empty());
}

async fn shows_and_touches_an_emulator() {
    let (android, devices) = on().await;
    android.avd("Pixel_9", "Pixel 9");
    let mut states = devices.subscribe();
    devices.open(chat("a"), "Pixel_9", false).await.unwrap();
    let mut viewer = Viewer::open(&devices, "Pixel_9", 540, 1200).await;
    let (width, height, color) = viewer.until(|_| true).await;
    assert_eq!((width, height), (540, 1200));
    assert!(near(color, [200, 0, 0]), "{color:?}");
    assert!(
        viewer.is_quiet(Duration::from_millis(300)).await,
        "a still screen sends nothing"
    );
    assert_eq!(android.looks(), 1);
    android.show(android.screen());
    assert!(
        viewer.is_quiet(Duration::from_millis(300)).await,
        "the same again is no picture"
    );

    let touch = |phase, x, y| FromViewer::Touch {
        phase,
        x,
        y,
        finger: 0,
    };
    android.calls();
    viewer.send(&touch(TouchPhase::Down, 0.5, 0.25)).await;
    viewer.send(&touch(TouchPhase::Up, 0.5, 0.25)).await;
    viewer
        .send(&FromViewer::Button {
            button: Button::Back,
        })
        .await;
    let text = |text: &str| FromViewer::Text {
        text: text.to_owned(),
    };
    viewer.send(&text("a B")).await;
    assert_eq!(
        told(&android, 4).await,
        [
            "touch 0 539,599 1",
            "touch 0 539,599 0",
            "key GoBack0 2",
            "key a B0 2",
        ]
    );
    let paste = ["key 29 0", "key 47 2", "key 29 1"];
    viewer.send(&text("ä")).await;
    let told_first = told(&android, 4).await;
    assert_eq!(
        (&*told_first[0], &told_first[1..]),
        ("clipboard ä", &paste.map(String::from)[..])
    );
    // The app has time to take the first from the clipboard.
    let pasted = Instant::now();
    viewer.send(&text("ö")).await;
    let told_second = told(&android, 4).await;
    assert_eq!(told_second[0], "clipboard ö");
    assert!(pasted.elapsed() > Duration::from_millis(300));
    // One step of the wheel is a way of several movements.
    let wheel = FromViewer::Scroll {
        x: 0.5,
        y: 0.5,
        delta_x: 0.0,
        delta_y: 3.0,
    };
    viewer.send(&wheel).await;
    assert_eq!(
        told(&android, 7).await,
        [
            "touch 10 539,1199 1",
            "touch 10 539,1170 1",
            "touch 10 539,1098 1",
            "touch 10 539,1062 1",
            "touch 10 539,1044 1",
            "touch 10 539,1026 1",
            "touch 10 539,1026 0",
        ]
    );
    // Turned to the left the glass stays as it was.
    let turned = Screen {
        held: 1,
        turns: 1,
        color: [0, 0, 200],
        ..android.screen()
    };
    android.show(turned);
    let (width, height, _) = viewer.until(|(.., color)| near(*color, [0, 0, 200])).await;
    assert_eq!((width, height), (540, 243));
    viewer.send(&touch(TouchPhase::Down, 0.0, 0.0)).await;
    assert_eq!(told(&android, 1).await, ["touch 0 1079,0 1"]);
    // An app that stays upright is shown so, however the emulator is held.
    android.show(Screen { turns: 0, ..turned });
    viewer.until(|(_, height, _)| *height == 1200).await;
    viewer.send(&touch(TouchPhase::Down, 0.0, 0.0)).await;
    assert_eq!(told(&android, 1).await, ["touch 0 0,0 1"]);
    let still = devices.screenshot("Pixel_9").await.unwrap();
    assert!(
        still.ends_with(b"of adb"),
        "the emulator's lies on its side"
    );

    // A second viewer sees the same source, in the larger of both sizes.
    android.show(Screen {
        held: 0,
        turns: 0,
        ..turned
    });
    let mut second = Viewer::open(&devices, "Pixel_9", 1080, 2400).await;
    second.until(|(width, ..)| *width == 1080).await;
    assert_eq!(android.looks(), 1);
    drop(second);
    viewer.until(|(width, ..)| *width == 540).await;
    viewer.send(&FromViewer::Pause).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(android.looks(), 1, "it may come back at once");
    tokio::time::sleep(Duration::from_millis(5200)).await;
    assert_eq!(android.looks(), 0, "nobody looks");
    viewer.send(&FromViewer::Resume).await;
    android.show(Screen {
        color: [0, 200, 0],
        ..android.screen()
    });
    viewer.until(|(.., color)| near(*color, [0, 200, 0])).await;

    devices.shutdown("Pixel_9").await.unwrap();
    until(&mut states, |now| is(now, "Pixel_9", DeviceState::Stopped)).await;
    let waiting = loop {
        if let Message::Text(text) = viewer.reader.next().await.unwrap() {
            break serde_json::from_str::<FromServer>(&text).unwrap();
        }
    };
    assert!(matches!(waiting, FromServer::Waiting { .. }), "{waiting:?}");
    // It comes back without a new connection.
    devices.open(chat("a"), "Pixel_9", false).await.unwrap();
    viewer.until(|_| true).await;
    devices.shutdown("Pixel_9").await.unwrap();
}

async fn keeps_only_the_newest_picture_for_a_slow_viewer() {
    let (android, devices) = on().await;
    android.avd("Pixel_9", "Pixel 9");
    devices.open(chat("a"), "Pixel_9", false).await.unwrap();
    let mut viewer = Viewer::open(&devices, "Pixel_9", 270, 600).await;
    // The first picture is taken but not acknowledged.
    viewer.picture().await;
    for shade in 1..=20 {
        android.show(Screen {
            color: [0, 0, shade * 10],
            ..android.screen()
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(viewer.is_quiet(Duration::from_millis(100)).await);
    viewer.send(&FromViewer::Ack).await;
    let mut taken = 1;
    while !near(viewer.picture().await.2, [0, 0, 200]) {
        viewer.send(&FromViewer::Ack).await;
        taken += 1;
    }
    assert!(taken <= 2, "{taken} pictures instead of the newest");
    devices.shutdown("Pixel_9").await.unwrap();
}

async fn shows_and_touches_a_phone() {
    let (android, devices) = on().await;
    android.plug("PHONE", "device");
    let mut viewer = Viewer::open(&devices, "PHONE", 540, 1200).await;
    let (width, height, color) = viewer.until(|_| true).await;
    assert_eq!((width, height), (144, 320));
    // What ffmpeg makes of the same video.
    assert!(near(color, [243, 243, 243]) || color[0] > 200, "{color:?}");
    let calls = android.calls();
    assert!(calls[0].contains("max_size=1200 "), "{calls:?}");
    assert_eq!(android.servers(), 1);
    viewer
        .send(&FromViewer::Touch {
            phase: TouchPhase::Down,
            x: 0.5,
            y: 0.5,
            finger: 0,
        })
        .await;
    viewer
        .send(&FromViewer::Key {
            key: Key::Enter,
            shift: false,
        })
        .await;
    let all = async {
        while android.controls().len() < 60 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), all)
        .await
        .unwrap();
    let controls = android.controls();
    assert_eq!(controls[..2], [2, 0]);
    assert_eq!(controls[10..18], [0, 0, 0, 72, 0, 0, 0, 160]);
    assert_eq!(controls[32..38], [0, 0, 0, 0, 0, 66]);

    drop(viewer);
    let ended = async {
        while android.servers() > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(8), ended)
        .await
        .unwrap();
}

async fn reads_and_changes_settings() {
    let (android, devices) = on().await;
    android.plug("PHONE", "device");
    android.answer("cmd uimode night", "Night mode: yes\n", 0);
    android.answer("font_scale", "1.15\n", 0);
    android.answer("animator_duration_scale", "0\n", 0);
    android.answer("wifi_on", "1\n", 0);
    android.answer("wm size", "Physical size: 1080x2400\n", 0);
    let focus = "  mCurrentFocus=Window{1a u0 org.example.app/org.example.app.Main}\n";
    android.answer("dumpsys window", focus, 0);
    let detail = devices.detail("PHONE").await.unwrap();
    assert_eq!(detail.appearance, Some(DeviceAppearance::Dark));
    assert_eq!(detail.text_size, Some(DeviceTextSize::Large));
    assert_eq!(
        (detail.reduce_motion, detail.network),
        (Some(true), Some(true))
    );
    assert_eq!(detail.foreground_app.as_deref(), Some("org.example.app"));

    let act = async |action| {
        android.calls();
        let input = DeviceActionInput {
            device_id: "PHONE".to_owned(),
            action,
        };
        let done = devices.action(&input).await;
        let reads = |call: &String| call.starts_with("settings get") || call.starts_with("dumpsys");
        let mut calls = android.calls();
        calls.retain(|call| !reads(call) && call != "cmd uimode night");
        (done.map(drop), calls)
    };
    let (done, calls) = act(DeviceAction::SetAppearance {
        value: DeviceAppearance::Light,
    })
    .await;
    assert_eq!(
        (done, calls),
        (Ok(()), vec!["cmd uimode night no".to_owned()])
    );
    let (_, calls) = act(DeviceAction::SetOrientation {
        value: DeviceOrientation::LandscapeLeft,
    })
    .await;
    assert_eq!(calls, ["wm size", "cmd window user-rotation lock 1"]);
    let (_, calls) = act(DeviceAction::OpenUrl {
        url: "https://a.b/?q='x'&y".to_owned(),
    })
    .await;
    assert_eq!(
        calls,
        [r"am start -a android.intent.action.VIEW -d 'https://a.b/?q='\''x'\''&y'"]
    );
    android.answer("nothing://", "Error: Activity not started\n", 1);
    let (done, _) = act(DeviceAction::OpenUrl {
        url: "nothing://x".to_owned(),
    })
    .await;
    assert_eq!(
        done.unwrap_err().message,
        "No app on the device opens this address."
    );
    let (done, _) = act(DeviceAction::SetLocation {
        latitude: 1.0,
        longitude: 2.0,
    })
    .await;
    assert_eq!(done.unwrap_err().reason, Reason::Unsupported);
    android.answer("pm grant", "SecurityException: not requested", 255);
    let (done, _) = act(DeviceAction::SetPermission {
        app: "org.example.app".to_owned(),
        permission: DevicePermission::Photos,
        decision: DevicePermissionDecision::Grant,
    })
    .await;
    assert!(
        done.unwrap_err()
            .message
            .contains("does not ask for this permission")
    );

    let still = devices.screenshot("PHONE").await.unwrap();
    assert!(still.starts_with(fake::PNG));
}

async fn gives_agents_what_they_ask_for() {
    let (android, devices) = on().await;
    android.avd("Pixel_9", "Pixel 9");
    let me = chat("a");
    let call = async |tool: &str, input: Value| {
        let answer = devices.tool(&me, tool, &input).await;
        let text = match &answer.content[0] {
            ToolContent::Text(text) => text.clone(),
            other => panic!("{other:?}"),
        };
        (answer, text)
    };
    let (answer, text) = call("device_screenshot", json!({})).await;
    assert!(answer.is_error);
    assert_eq!(
        text,
        "No device is open in this chat. Call device_open first."
    );
    let (_, text) = call("device_list", json!({})).await;
    let listed: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(listed["devices"][0]["deviceId"], "Pixel_9");
    assert_eq!(listed["devices"][0]["state"], "stopped");

    android.answer("'mDisplayId=0 '", "cur=1080x2400\n", 0);
    let (answer, text) = call("device_open", json!({})).await;
    assert!(!answer.is_error, "{text}");
    let opened: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (&opened["width"], &opened["height"]),
        (&json!(540), &json!(1200))
    );
    let state = devices.subscribe().borrow().clone();
    assert!(state.sessions[0].by_agent && is(&state, "Pixel_9", DeviceState::Ready));

    // A dialog, which does not fill the screen.
    let tree = "<?xml version='1.0'?><hierarchy><node class=\"android.widget.FrameLayout\" bounds=\"[14,80][1066,1453]\"><node class=\"android.widget.Button\" text=\"Save\" clickable=\"true\" bounds=\"[40,100][240,200]\" /></node></hierarchy>UI hierchary dumped to: /dev/tty\n";
    android.answer("uiautomator dump", tree, 0);
    let (answer, text) = call("device_elements", json!({})).await;
    assert!(!answer.is_error, "{text}");
    assert!(
        text.ends_with("\n70,75 Button \"Save\" clickable"),
        "{text}"
    );

    let (answer, _) = call("device_screenshot", json!({})).await;
    assert!(matches!(&answer.content[1], ToolContent::Jpeg(data) if data.starts_with("/9j/")));

    android.calls();
    for (tool, input, expected) in [
        (
            "device_tap",
            json!({"x": 270, "y": 600}),
            "input tap 540 1200",
        ),
        (
            "device_tap",
            json!({"x": 0, "y": 1200, "holdMs": 800}),
            "input swipe 0 2399 0 2399 800",
        ),
        (
            "device_swipe",
            json!({"fromX": 270, "fromY": 900, "toX": 270, "toY": 300}),
            "input swipe 540 1800 540 600 300",
        ),
        (
            "device_press",
            json!({"key": "backspace", "times": 3}),
            "input keyevent 67 67 67",
        ),
        (
            "device_launch",
            json!({"app": "org.example.app"}),
            "monkey -p 'org.example.app' -c android.intent.category.LAUNCHER 1",
        ),
        (
            "device_logs",
            json!({"app": "org.example.app", "level": "warning", "lines": 5}),
            "id=$(pidof -s 'org.example.app') || exit 9; logcat -d -v time '*:W' --pid=$id | tail -n 5",
        ),
    ] {
        let (answer, text) = call(tool, input).await;
        assert!(!answer.is_error, "{tool}: {text}");
        assert_eq!(android.calls().last().unwrap(), expected);
    }
    let (answer, text) = call("device_tap", json!({"x": 700, "y": 600})).await;
    assert!(
        answer.is_error && text.starts_with("The screen is 540 × 1200 now."),
        "{text}"
    );
    android.calls();
    let (answer, text) = call(
        "device_type",
        json!({"text": "hello world", "submit": true}),
    )
    .await;
    assert!(!answer.is_error, "{text}");
    assert_eq!(
        android.calls(),
        [
            "clipboard hello world",
            "key 29 0",
            "key 47 2",
            "key 29 1",
            "key 28 2"
        ]
    );

    let app = android.dir.path().join("app.apk");
    std::fs::write(&app, "good").unwrap();
    let (answer, _) = call("device_install", json!({ "path": app })).await;
    assert!(!answer.is_error);
    std::fs::write(&app, "bad").unwrap();
    let (answer, text) = call("device_install", json!({ "path": app })).await;
    assert!(
        answer.is_error && text.contains("INSTALL_PARSE_FAILED_NOT_APK"),
        "{text}"
    );

    let (_, text) = call("device_close", json!({"shutdown": true})).await;
    assert_eq!(text, "The device is off.");
}

async fn keeps_the_devices_of_each_chat() {
    let (android, devices) = on().await;
    android.plug("PHONE", "device");
    android.plug("TABLET", "device");
    let mut states = devices.subscribe();
    for (id, device) in [
        ("a", "PHONE"),
        ("a", "TABLET"),
        ("b", "PHONE"),
        ("a", "PHONE"),
    ] {
        devices.open(chat(id), device, false).await.unwrap();
    }
    let open = |state: &DeviceServiceState| {
        let sessions = state.sessions.iter();
        let mut open: Vec<String> = sessions
            .map(|one| format!("{}:{}", one.thread_id, one.device_id))
            .collect();
        open.sort();
        open.join(" ")
    };
    assert_eq!(open(&states.borrow()), "a:PHONE a:TABLET b:PHONE");
    // A phone that is unplugged stays in its tabs, which say what to do.
    until(&mut states, |now| {
        now.devices.iter().all(|one| one.version.is_some())
    })
    .await;
    android.unplug("PHONE");
    let state = until(&mut states, |now| is(now, "PHONE", DeviceState::Offline)).await;
    let phone = state.devices.iter().find(|one| one.id == "PHONE").unwrap();
    assert_eq!(
        (phone.name.as_str(), &phone.serial),
        ("Fake Phone 1", &None)
    );
    let error = devices.detail("PHONE").await.unwrap_err();
    assert!(error.message.starts_with("Fake Phone 1 is not connected."));
    let error = devices.shutdown("TABLET").await.unwrap_err();
    assert_eq!(error.reason, Reason::Unsupported);

    devices.close(&chat("a"), "TABLET");
    assert_eq!(open(&states.borrow()), "a:PHONE b:PHONE");
    devices.chat_ended(&chat("a"));
    devices.close(&chat("b"), "PHONE");
    assert_eq!(
        states.borrow().devices.len(),
        1,
        "the unplugged phone is forgotten"
    );
    let error = devices.open(chat("a"), "PHONE", false).await.unwrap_err();
    assert_eq!(error.reason, Reason::NotFound);
}
