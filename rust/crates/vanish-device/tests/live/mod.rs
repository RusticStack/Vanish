//! The same on a real device, which `VANISH_TEST_DEVICE` names: started when it is off, and then
//! turned off again. Prints what it measured. Uses the settings app of Android, and undoes what it
//! changes there. With `VANISH_TEST_OUT` the pictures are kept in that folder.

use std::path::PathBuf;

use vanish_contracts::{DeviceElement, DeviceElements, DeviceOrientation as Turn};

use super::*;

const SETTINGS: &str = "com.android.settings";
/// Its search is an app of its own, which stays in front when only the settings end.
const SEARCH: &str = "com.google.android.settings.intelligence";

pub async fn run(id: &str) {
    let folder = tempfile::tempdir().unwrap();
    let devices = Devices::new(DevicesOptions {
        logs: folder.path().to_owned(),
        variables: Box::new(|name| std::env::var_os(name)),
    });
    devices.configure(true, true);
    let started = Instant::now();
    let state = devices.list().await.unwrap();
    println!("listed after {:?}: {:#?}", started.elapsed(), state.devices);
    let was_off = is(&state, id, DeviceState::Stopped);
    let mut states = devices.subscribe();
    let started = Instant::now();
    devices.open(chat("live"), id, false).await.unwrap();
    println!("open answered after {:?}", started.elapsed());
    let ready = states.wait_for(|now| {
        let device = now.devices.iter().find(|device| device.id == id).unwrap();
        assert!(device.problem.is_none(), "{device:#?}");
        device.state == DeviceState::Ready
    });
    drop(ready.await.unwrap());
    println!("ready after {:?}", started.elapsed());

    let test = Live {
        devices,
        id: id.to_owned(),
    };
    test.see().await;
    test.read_and_type().await;
    test.turn().await;
    test.change().await;
    test.tools().await;
    if was_off {
        let started = Instant::now();
        test.devices.shutdown(id).await.unwrap();
        println!("off after {:?}", started.elapsed());
    }
}

struct Live {
    devices: Devices,
    id: String,
}

fn keep(name: &str, bytes: &[u8]) {
    if let Some(folder) = std::env::var_os("VANISH_TEST_OUT") {
        std::fs::write(PathBuf::from(folder).join(name), bytes).unwrap();
    }
}

fn middle(screen: &DeviceElements, element: &DeviceElement) -> (f64, f64) {
    let [x, y, width, height] = element.bounds.map(f64::from);
    (
        (x + width / 2.0) / f64::from(screen.width),
        (y + height / 2.0) / f64::from(screen.height),
    )
}

impl Live {
    async fn act(&self, action: DeviceAction) -> vanish_contracts::DeviceDetail {
        let device_id = self.id.clone();
        self.devices
            .action(&DeviceActionInput { device_id, action })
            .await
            .unwrap()
    }

    async fn settings(&self) {
        let app = SETTINGS.to_owned();
        for app in [SEARCH, SETTINGS] {
            let app = app.to_owned();
            self.act(DeviceAction::TerminateApp { app }).await;
        }
        self.act(DeviceAction::LaunchApp { app }).await;
        self.shows("the settings", |element| {
            element.label.as_deref() == Some("Settings")
        })
        .await;
    }

    /// Reads the screen until it has such an element.
    async fn shows(
        &self,
        what: &str,
        wanted: impl Fn(&DeviceElement) -> bool,
    ) -> (DeviceElements, DeviceElement) {
        let mut last = None;
        for _ in 0..20 {
            let read = self.devices.elements(&self.id).await;
            if let Ok(screen) = &read
                && let Some(element) = screen.elements.iter().find(|element| wanted(element))
            {
                return (screen.clone(), element.clone());
            }
            last = Some(read);
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        panic!("no {what}: {last:#?}");
    }

    async fn tap(&self, viewer: &mut Viewer, (x, y): (f64, f64)) {
        for phase in [TouchPhase::Down, TouchPhase::Up] {
            let finger = 0;
            viewer
                .send(&FromViewer::Touch {
                    phase,
                    x,
                    y,
                    finger,
                })
                .await;
        }
    }

    /// Pictures come, stop when nothing moves, and follow the finger and the wheel.
    async fn see(&self) {
        self.settings().await;
        let started = Instant::now();
        let mut viewer = Viewer::open(&self.devices, &self.id, 540, 1200).await;
        let first = viewer.bytes().await;
        println!(
            "first picture after {:?}, {} bytes",
            started.elapsed(),
            first.len()
        );
        keep("first.jpeg", &first);
        viewer.send(&FromViewer::Ack).await;
        let mut quiet = 0;
        while !viewer.is_quiet(Duration::from_secs(2)).await {
            viewer.send(&FromViewer::Ack).await;
            quiet += 1;
            assert!(quiet < 200, "a still screen sends on");
        }
        println!("quiet after {quiet} more pictures");

        let before = self.devices.elements(&self.id).await.unwrap();
        // Reading the elements may have changed something.
        while !viewer.is_quiet(Duration::from_secs(1)).await {
            viewer.send(&FromViewer::Ack).await;
        }
        let started = Instant::now();
        viewer
            .send(&FromViewer::Scroll {
                x: 0.5,
                y: 0.6,
                delta_x: 0.0,
                delta_y: 15.0,
            })
            .await;
        let (mut count, mut size) = (0, 0);
        // An emulator that has just started takes its time.
        let mut patience = Duration::from_secs(10);
        while let Ok(bytes) = tokio::time::timeout(patience, viewer.bytes()).await {
            if count == 0 {
                println!("the wheel moved something after {:?}", started.elapsed());
                patience = Duration::from_secs(1);
            }
            (count, size) = (count + 1, size + bytes.len());
            viewer.send(&FromViewer::Ack).await;
            keep("scrolled.jpeg", &bytes);
        }
        assert!(count > 0, "the wheel did nothing");
        println!("scrolled in {count} pictures of {} bytes", size / count);
        let after = self.devices.elements(&self.id).await.unwrap();
        assert_ne!(before.elements, after.elements);
        viewer
            .send(&FromViewer::Scroll {
                x: 0.5,
                y: 0.4,
                delta_x: 0.0,
                delta_y: -40.0,
            })
            .await;
        self.shows("top", |element| {
            element.label.as_deref() == Some("Settings")
        })
        .await;
        // Both wheels must not have opened anything.
        let detail = self.devices.detail(&self.id).await.unwrap();
        assert_eq!(detail.foreground_app.as_deref(), Some(SETTINGS));
        viewer
            .send(&FromViewer::Button {
                button: Button::Home,
            })
            .await;
        for _ in 0..20 {
            let detail = self.devices.detail(&self.id).await.unwrap();
            if detail.foreground_app.as_deref() != Some(SETTINGS) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        panic!("the home button did nothing");
    }

    /// Finds the search, taps it by its place and writes into it.
    async fn read_and_type(&self) {
        self.settings().await;
        let mut viewer = Viewer::open(&self.devices, &self.id, 540, 1200).await;
        viewer.until(|_| true).await;
        let search = |element: &DeviceElement| {
            let label = element.label.as_deref().unwrap_or_default();
            label.to_lowercase().contains("search")
        };
        let (screen, element) = self.shows("search", search).await;
        self.tap(&mut viewer, middle(&screen, &element)).await;
        let editable = |element: &DeviceElement| element.traits.iter().any(|one| one == "editable");
        self.shows("field", editable).await;
        for text in ["Vanish", " äöü €", " it's \"100%\" & <b>"] {
            viewer
                .send(&FromViewer::Text {
                    text: text.to_owned(),
                })
                .await;
        }
        let holds = |text: &'static str| {
            move |element: &DeviceElement| {
                editable(element) && element.label.as_deref() == Some(text)
            }
        };
        self.shows("text", holds("Vanish äöü € it's \"100%\" & <b>"))
            .await;
        for (key, shift) in [(Key::SelectAll, false), (Key::Backspace, false)] {
            viewer.send(&FromViewer::Key { key, shift }).await;
        }
        viewer
            .send(&FromViewer::Text {
                text: "abc".to_owned(),
            })
            .await;
        viewer
            .send(&FromViewer::Key {
                key: Key::Left,
                shift: true,
            })
            .await;
        viewer
            .send(&FromViewer::Text {
                text: "d".to_owned(),
            })
            .await;
        self.shows("shorter text", holds("abd")).await;
        let long = "word ".repeat(400);
        let started = Instant::now();
        viewer.send(&FromViewer::Text { text: long.clone() }).await;
        let whole = format!("abd{long}");
        self.shows("long text", |element| {
            // The label of an element is cut.
            let label = element.label.as_deref().unwrap_or_default();
            editable(element) && label.len() > 200 && whole.starts_with(label.trim_end_matches('…'))
        })
        .await;
        println!("a long text took less than {:?}", started.elapsed());
        viewer
            .send(&FromViewer::Button {
                button: Button::Back,
            })
            .await;
        viewer
            .send(&FromViewer::Button {
                button: Button::Home,
            })
            .await;
    }

    /// On its side the picture is wide, and a finger still hits what it points at.
    async fn turn(&self) {
        let mut viewer = Viewer::open(&self.devices, &self.id, 600, 600).await;
        let upright = viewer.until(|_| true).await;
        assert!(upright.0 < upright.1, "{upright:?}");
        for value in [Turn::LandscapeLeft, Turn::LandscapeRight] {
            self.act(DeviceAction::SetOrientation { value }).await;
            self.settings().await;
            let limit = Duration::from_secs(20);
            let wide =
                tokio::time::timeout(limit, viewer.until(|(width, height, _)| width > height));
            println!("{value:?}: {:?}", wide.await.unwrap());
            let (screen, element) = self
                .shows("entry", |element| {
                    let label = element.label.as_deref().unwrap_or_default();
                    ["Network & internet", "Connected devices"].contains(&label)
                })
                .await;
            assert!(screen.width > screen.height);
            self.tap(&mut viewer, middle(&screen, &element)).await;
            self.shows("page behind the entry", |element| {
                let label = element.label.as_deref().unwrap_or_default();
                ["Navigate up", "Back"].contains(&label)
            })
            .await;
            viewer
                .send(&FromViewer::Button {
                    button: Button::Home,
                })
                .await;
            // Phones keep their home screen upright, however they are held.
            viewer.until(|(width, height, _)| width < height).await;
        }
        self.act(DeviceAction::SetOrientation {
            value: Turn::Portrait,
        })
        .await;
        viewer.until(|(width, height, _)| width < height).await;
    }

    async fn change(&self) {
        let before = self.devices.detail(&self.id).await.unwrap();
        println!("{before:?}");
        let dark = DeviceAppearance::Dark;
        let detail = self.act(DeviceAction::SetAppearance { value: dark }).await;
        assert_eq!(detail.appearance, Some(dark));
        let large = DeviceTextSize::Large;
        let detail = self.act(DeviceAction::SetTextSize { value: large }).await;
        assert_eq!(detail.text_size, Some(large));
        let detail = self
            .act(DeviceAction::SetReduceMotion { value: true })
            .await;
        assert_eq!(detail.reduce_motion, Some(true));
        let detail = self.act(DeviceAction::SetNetwork { value: false }).await;
        assert_eq!(detail.network, Some(false));
        let detail = self.act(DeviceAction::SetNetwork { value: true }).await;
        assert_eq!(detail.network, Some(true));
        self.act(DeviceAction::SetReduceMotion { value: false })
            .await;
        if let Some(value) = before.text_size {
            self.act(DeviceAction::SetTextSize { value }).await;
        }
        if let Some(value) = before.appearance {
            self.act(DeviceAction::SetAppearance { value }).await;
        }
        self.act(DeviceAction::SetLocation {
            latitude: 52.52,
            longitude: 13.405,
        })
        .await;
        let still = self.devices.screenshot(&self.id).await.unwrap();
        assert!(still.starts_with(b"\x89PNG"));
        println!("a still of {} bytes", still.len());
        keep("still.png", &still);
    }

    async fn tools(&self) {
        let me = chat("live");
        for (tool, input) in [
            ("device_open", json!({ "deviceId": self.id })),
            ("device_launch", json!({ "app": SETTINGS, "restart": true })),
            ("device_elements", json!({})),
            (
                "device_swipe",
                json!({ "fromX": 200, "fromY": 900, "toX": 200, "toY": 300 }),
            ),
            ("device_tap", json!({ "x": 200, "y": 500 })),
            ("device_press", json!({ "key": "back" })),
            ("device_screenshot", json!({})),
            ("device_logs", json!({ "lines": 3 })),
            ("device_press", json!({ "key": "home" })),
        ] {
            let started = Instant::now();
            let answer = self.devices.tool(&me, tool, &input).await;
            println!("{tool} took {:?}", started.elapsed());
            for content in &answer.content {
                match content {
                    ToolContent::Text(text) => {
                        println!("{}", text.chars().take(700).collect::<String>());
                    }
                    ToolContent::Jpeg(data) => println!("a picture of {} characters", data.len()),
                }
            }
            assert!(!answer.is_error);
        }
    }
}
