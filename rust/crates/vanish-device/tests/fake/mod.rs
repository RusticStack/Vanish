//! A fake of all that is around the crate: the adb server with its devices, the programs `adb` and
//! `emulator` (this test program under their names), and an emulator's control interface.

use std::collections::HashMap;
use std::future::poll_fn;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytes::{BufMut as _, Bytes, BytesMut};
use prost::Message;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use vanish_device::{Devices, DevicesOptions};

const TOKEN: &str = "c2VjcmV0+/=";
pub const VIDEO: &[u8] = include_bytes!("screen.h264");
pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\nand the rest";

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

// ---- the programs ----

/// Is `adb` or `emulator` when it was started under their names.
pub fn run_if_started_as_one() -> Option<ExitCode> {
    let name = std::env::current_exe().ok()?;
    let name = name.file_stem()?.to_str()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    match name {
        "adb" => Some(adb(&args)),
        "emulator" => Some(emulator(&args)),
        _ => None,
    }
}

fn ask_server(request: &str) -> std::net::TcpStream {
    let port: u16 = std::env::var("ANDROID_ADB_SERVER_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(stream, "{:04x}{request}", request.len()).unwrap();
    stream
}

fn adb(args: &[String]) -> ExitCode {
    let ["-s", serial, "emu", words @ ..] =
        &args.iter().map(String::as_str).collect::<Vec<_>>()[..]
    else {
        eprintln!("the fake adb knows only -s <serial> emu");
        return ExitCode::FAILURE;
    };
    let mut answer = String::new();
    ask_server(&format!("fake:console:{serial}:{}", words.join(" ")))
        .read_to_string(&mut answer)
        .unwrap();
    println!("{answer}");
    ExitCode::SUCCESS
}

fn emulator(args: &[String]) -> ExitCode {
    let root = PathBuf::from(std::env::var("ANDROID_HOME").unwrap());
    let root = root.parent().unwrap();
    std::fs::write(root.join("started"), args.join(" ")).unwrap();
    if let Ok(message) = std::fs::read_to_string(root.join("fail")) {
        println!("{message}");
        return ExitCode::FAILURE;
    }
    let value = |name: &str| {
        let at = args.iter().position(|arg| arg == name).unwrap();
        args[at + 1].clone()
    };
    let mut link = ask_server(&format!(
        "host:emulator:{}:{}:{}",
        value("-port"),
        value("-grpc"),
        value("-avd")
    ));
    // It runs until its console is told to end it.
    let _ = link.read(&mut [0]);
    ExitCode::SUCCESS
}

// ---- the adb server ----

#[derive(Clone)]
pub struct Device {
    pub serial: String,
    pub state: String,
    pub avd: String,
    pub booted: bool,
    transport: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
    /// How the emulator is held, in quarter turns to the left.
    pub held: i32,
    /// How Android has turned what it shows.
    pub turns: i32,
    pub color: [u8; 3],
}

pub struct Android {
    pub dir: tempfile::TempDir,
    port: u16,
    fake: Arc<Fake>,
}

struct Fake {
    root: PathBuf,
    devices: Mutex<Vec<Device>>,
    changes: watch::Sender<usize>,
    /// What devices and consoles were told, in order.
    calls: Mutex<Vec<String>>,
    requests: AtomicUsize,
    answers: Mutex<Vec<(String, String, u8)>>,
    pushed: Mutex<HashMap<String, usize>>,
    screen: watch::Sender<Screen>,
    looks: AtomicUsize,
    /// Connections to each scrcpy server that runs.
    servers: Mutex<HashMap<String, usize>>,
    controls: Mutex<Vec<u8>>,
    boots: std::sync::atomic::AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap()
}

impl Android {
    pub async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let sdk = dir.path().join("sdk");
        let me = std::env::current_exe().unwrap();
        for (folder, name) in [("platform-tools", "adb"), ("emulator", "emulator")] {
            std::fs::create_dir_all(sdk.join(folder)).unwrap();
            let program = sdk.join(folder).join(exe(name));
            if std::fs::hard_link(&me, &program).is_err() {
                std::fs::copy(&me, &program).unwrap();
            }
        }
        for folder in ["avd", "Temp/avd/running"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let fake = Arc::new(Fake {
            root: dir.path().to_owned(),
            devices: Mutex::default(),
            changes: watch::Sender::new(0),
            calls: Mutex::default(),
            requests: AtomicUsize::new(0),
            answers: Mutex::default(),
            pushed: Mutex::default(),
            screen: watch::Sender::new(Screen {
                width: 1080,
                height: 2400,
                held: 0,
                turns: 0,
                color: [200, 0, 0],
            }),
            looks: AtomicUsize::new(0),
            servers: Mutex::default(),
            controls: Mutex::default(),
            boots: true.into(),
        });
        let serving = Arc::clone(&fake);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(Arc::clone(&serving).serve(stream));
            }
        });
        Self { dir, port, fake }
    }

    /// Devices of this computer, not switched on yet.
    pub fn service(&self) -> Devices {
        let root = self.dir.path().to_owned();
        let port = self.port.to_string();
        Devices::new(DevicesOptions {
            logs: root.join("logs"),
            variables: Box::new(move |name| {
                Some(match name {
                    "ANDROID_HOME" => root.join("sdk").into(),
                    "ANDROID_AVD_HOME" => root.join("avd").into(),
                    "LOCALAPPDATA" => root.clone().into(),
                    "XDG_RUNTIME_DIR" => root.join("Temp").into(),
                    "ANDROID_ADB_SERVER_PORT" => port.clone().into(),
                    _ => return None,
                })
            }),
        })
    }

    pub fn avd(&self, id: &str, name: &str) {
        let folder = self.dir.path().join("avd");
        let content = folder.join(format!("{id}.avd"));
        std::fs::create_dir_all(&content).unwrap();
        let entry = format!("path={}\ntarget=android-36", content.display());
        std::fs::write(folder.join(format!("{id}.ini")), entry).unwrap();
        let config = format!("avd.ini.displayname={name}");
        std::fs::write(content.join("config.ini"), config).unwrap();
    }

    pub fn plug(&self, serial: &str, state: &str) {
        self.fake.plug(Device {
            serial: serial.to_owned(),
            state: state.to_owned(),
            avd: String::new(),
            booted: true,
            transport: 0,
        });
    }

    pub fn unplug(&self, serial: &str) {
        lock(&self.fake.devices).retain(|device| device.serial != serial);
        self.fake.changed();
    }

    /// Lets emulators start up to a point only, or to the end.
    pub fn boots(&self, boots: bool) {
        self.fake.boots.store(boots, Ordering::SeqCst);
        if boots {
            self.fake.change(|device| device.booted = true);
        }
    }

    /// What a device answers to commands that begin so, or contain it.
    pub fn answer(&self, command: &str, output: &str, code: u8) {
        lock(&self.fake.answers).insert(0, (command.to_owned(), output.to_owned(), code));
    }

    /// What devices and consoles were told since the last call.
    pub fn calls(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.fake.calls))
    }

    pub fn requests(&self) -> usize {
        self.fake.requests.load(Ordering::SeqCst)
    }

    pub fn show(&self, screen: Screen) {
        self.fake.screen.send_replace(screen);
    }

    pub fn screen(&self) -> Screen {
        *self.fake.screen.borrow()
    }

    /// How many ask an emulator for its pictures now.
    pub fn looks(&self) -> usize {
        self.fake.looks.load(Ordering::SeqCst)
    }

    pub fn controls(&self) -> Vec<u8> {
        lock(&self.fake.controls).clone()
    }

    pub fn servers(&self) -> usize {
        lock(&self.fake.servers).len()
    }
}

async fn request(stream: &mut TcpStream) -> Option<String> {
    let mut length = [0; 4];
    stream.read_exact(&mut length).await.ok()?;
    let length = usize::from_str_radix(std::str::from_utf8(&length).ok()?, 16).ok()?;
    let mut text = vec![0; length];
    stream.read_exact(&mut text).await.ok()?;
    String::from_utf8(text).ok()
}

async fn okay(stream: &mut TcpStream) {
    let _ = stream.write_all(b"OKAY").await;
}

async fn fail(stream: &mut TcpStream, why: &str) {
    let _ = stream
        .write_all(format!("FAIL{:04x}{why}", why.len()).as_bytes())
        .await;
}

fn packet(id: u8, content: &[u8]) -> Vec<u8> {
    let mut packet = vec![id];
    packet.extend(u32::try_from(content.len()).unwrap().to_le_bytes());
    packet.extend(content);
    packet
}

fn turned(screen: Screen) -> String {
    format!("mRotation=ROTATION_{}\n", screen.turns * 90)
}

impl Fake {
    fn changed(&self) {
        self.changes.send_modify(|changes| *changes += 1);
    }

    fn change(&self, change: impl FnMut(&mut Device)) {
        lock(&self.devices).iter_mut().for_each(change);
        self.changed();
    }

    fn plug(&self, mut device: Device) {
        self.changed();
        device.transport = *self.changes.borrow();
        let mut devices = lock(&self.devices);
        devices.retain(|one| one.serial != device.serial);
        devices.push(device);
        drop(devices);
        self.changed();
    }

    fn device(&self, serial: &str) -> Option<Device> {
        let devices = lock(&self.devices);
        devices.iter().find(|one| one.serial == serial).cloned()
    }

    fn list(&self) -> String {
        lock(&self.devices)
            .iter()
            .map(|one| {
                format!(
                    "{:<22} {} model:fake transport_id:{}\n",
                    one.serial, one.state, one.transport
                )
            })
            .collect()
    }

    async fn serve(self: Arc<Self>, mut stream: TcpStream) {
        let mut serial = String::new();
        while let Some(request) = request(&mut stream).await {
            self.requests.fetch_add(1, Ordering::SeqCst);
            if let Some(wanted) = request.strip_prefix("host:transport:") {
                match self.device(wanted) {
                    None => fail(&mut stream, &format!("device '{wanted}' not found")).await,
                    Some(one) if one.state != "device" => {
                        fail(&mut stream, &format!("device {}.", one.state)).await;
                    }
                    Some(_) => okay(&mut stream).await,
                }
                wanted.clone_into(&mut serial);
            } else if request == "host:track-devices-l" {
                return self.track(stream).await;
            } else if let Some(about) = request.strip_prefix("host:emulator:") {
                return self.emulator(stream, about).await;
            } else if let Some(told) = request.strip_prefix("fake:console:") {
                return self.console(stream, told).await;
            } else if let Some(command) = request.strip_prefix("shell,v2,raw:") {
                okay(&mut stream).await;
                return self.shell(stream, &serial, command).await;
            } else if let Some(command) = request.strip_prefix("exec:") {
                okay(&mut stream).await;
                return self.exec(stream, command).await;
            } else if request == "sync:" {
                okay(&mut stream).await;
                return self.sync(stream).await;
            } else if let Some(name) = request.strip_prefix("localabstract:scrcpy_") {
                okay(&mut stream).await;
                return self.scrcpy(stream, name).await;
            } else {
                return fail(&mut stream, "unknown host service").await;
            }
        }
    }

    async fn track(&self, mut stream: TcpStream) {
        let mut changes = self.changes.subscribe();
        okay(&mut stream).await;
        loop {
            changes.mark_unchanged();
            let list = self.list();
            let told = format!("{:04x}{list}", list.len());
            if stream.write_all(told.as_bytes()).await.is_err() {
                return;
            }
            tokio::select! {
                _ = changes.changed() => {}
                _ = stream.read_u8() => return,
            }
        }
    }

    /// Lives as long as the emulator's program is connected.
    async fn emulator(self: Arc<Self>, mut stream: TcpStream, about: &str) {
        let [console, grpc, avd] = about.split(':').collect::<Vec<_>>()[..] else {
            return;
        };
        let serial = format!("emulator-{console}");
        let file = self
            .root
            .join(format!("Temp/avd/running/pid_{console}.ini"));
        let text =
            format!("port.serial={console}\navd.id={avd}\ngrpc.port={grpc}\ngrpc.token={TOKEN}\n");
        std::fs::write(&file, text).unwrap();
        let listener = TcpListener::bind(format!("127.0.0.1:{grpc}"))
            .await
            .unwrap();
        let control = tokio::spawn(Arc::clone(&self).control(listener));
        self.plug(Device {
            serial: serial.clone(),
            state: "offline".to_owned(),
            avd: avd.to_owned(),
            booted: false,
            transport: 0,
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        let booted = self.boots.load(Ordering::SeqCst);
        self.change(|one| {
            if one.serial == serial {
                "device".clone_into(&mut one.state);
                one.booted = booted;
            }
        });
        let mut changes = self.changes.subscribe();
        let killed = changes.wait_for(|_| self.device(&serial).is_none());
        tokio::select! {
            killed = killed => drop(killed),
            _ = stream.read_u8() => {}
        }
        lock(&self.devices).retain(|one| one.serial != serial);
        self.changed();
        control.abort();
        std::fs::remove_file(file).unwrap();
    }

    async fn console(&self, mut stream: TcpStream, told: &str) {
        lock(&self.calls).push(format!("console {told}"));
        if let Some(serial) = told.strip_suffix(":kill") {
            lock(&self.devices).retain(|one| one.serial != serial);
            self.changed();
        }
        let _ = stream.write_all(b"OK").await;
    }

    async fn shell(&self, mut stream: TcpStream, serial: &str, command: &str) {
        let device = self.device(serial).unwrap();
        if command.contains("com.genymobile.scrcpy.Server") {
            return self.server(stream, command).await;
        }
        let (output, code) = if command.contains("ro.product.model") {
            let is = |flag: bool| if flag { "1" } else { "" };
            let (avd, emulator) = (&device.avd, is(!device.avd.is_empty()));
            let booted = is(device.booted);
            (
                format!("{avd}\n\n{emulator}\n\nfake\nPhone 1\n16\n{booted}\n"),
                0,
            )
        } else if command.starts_with("while [") {
            let mut changes = self.changes.subscribe();
            let booted = changes.wait_for(|_| self.device(serial).is_none_or(|one| one.booted));
            drop(booted.await);
            (String::new(), 0)
        } else if command.contains("mRotation=") {
            (turned(*self.screen.borrow()), 0)
        } else if command.starts_with("uiautomator") {
            // As Android does: the tree itself comes only without the shell's packets.
            ("UI hierchary dumped to: /dev/tty\n".to_owned(), 0)
        } else if let Some(path) = command.strip_prefix("stat -c %s ") {
            match lock(&self.pushed).get(path) {
                Some(size) => (size.to_string(), 0),
                None => ("No such file".to_owned(), 1),
            }
        } else {
            lock(&self.calls).push(command.to_owned());
            let answers = lock(&self.answers);
            let answer = answers.iter().find(|(begins, ..)| command.contains(begins));
            answer.map_or((String::new(), 0), |(_, output, code)| {
                (output.clone(), *code)
            })
        };
        let mut answer = packet(1, output.as_bytes());
        answer.extend(packet(3, &[code]));
        let _ = stream.write_all(&answer).await;
    }

    /// Tells how Android has turned the screen, for as long as somebody reads.
    async fn turns(&self, mut stream: TcpStream) {
        let mut screen = self.screen.subscribe();
        loop {
            let told = turned(*screen.borrow_and_update());
            if stream.write_all(told.as_bytes()).await.is_err() {
                return;
            }
            tokio::select! {
                _ = screen.changed() => {}
                _ = stream.read_u8() => return,
            }
        }
    }

    async fn exec(&self, mut stream: TcpStream, command: &str) {
        if command.contains("configuration_changed") {
            return self.turns(stream).await;
        }
        let first = !lock(&self.calls).iter().any(|call| call == command);
        lock(&self.calls).push(command.to_owned());
        let answer = if first && command.starts_with("uiautomator") {
            // An app that opens has no window in front yet.
            b"ERROR: null root node returned by UiTestAutomationBridge.\n".to_vec()
        } else if command.starts_with("screencap -p") {
            [PNG, b" of adb"].concat()
        } else if command.starts_with("screencap") {
            let mut raw = Vec::new();
            for number in [1080_u32, 2400, 1, 1] {
                raw.extend(number.to_le_bytes());
            }
            raw.extend([0, 0, 200, 255].repeat(1080 * 2400));
            raw
        } else if let Some((_, size)) = command.split_once("package install -r -t -S ") {
            let mut app = vec![0; size.parse().unwrap()];
            stream.read_exact(&mut app).await.unwrap();
            if app.starts_with(b"bad") {
                b"Failure [INSTALL_PARSE_FAILED_NOT_APK]\n".to_vec()
            } else {
                b"Success\n".to_vec()
            }
        } else {
            let answers = lock(&self.answers);
            let answer = answers.iter().find(|(begins, ..)| command.contains(begins));
            answer.map_or(Vec::new(), |(_, output, _)| output.clone().into_bytes())
        };
        let _ = stream.write_all(&answer).await;
    }

    async fn sync(&self, mut stream: TcpStream) {
        let (mut path, mut size) = (String::new(), 0);
        loop {
            let mut id = [0; 4];
            if stream.read_exact(&mut id).await.is_err() {
                return;
            }
            let length = stream.read_u32_le().await.unwrap();
            if &id == b"DONE" {
                lock(&self.pushed).insert(path.clone(), size);
                stream.write_all(b"OKAY\0\0\0\0").await.unwrap();
                continue;
            }
            let mut content = vec![0; length as usize];
            stream.read_exact(&mut content).await.unwrap();
            match &id {
                b"SEND" => {
                    let text = String::from_utf8(content).unwrap();
                    text.split(',').next().unwrap().clone_into(&mut path);
                }
                b"DATA" => size += content.len(),
                _ => return,
            }
        }
    }

    /// scrcpy's server: it listens a moment after it was started.
    async fn server(&self, mut stream: TcpStream, command: &str) {
        let (_, id) = command.split_once("scid=").unwrap();
        let id = id[..8].to_owned();
        lock(&self.calls).push(command.replace(&id, "<id>"));
        tokio::time::sleep(Duration::from_millis(80)).await;
        lock(&self.servers).insert(id.clone(), 0);
        let _ = stream.read_u8().await;
        lock(&self.servers).remove(&id);
    }

    async fn scrcpy(&self, mut stream: TcpStream, id: &str) {
        let number = match lock(&self.servers).get_mut(id) {
            Some(connections) => {
                *connections += 1;
                *connections
            }
            // adb takes the connection and closes it.
            None => return,
        };
        if number == 1 {
            let mut head = vec![0];
            head.extend(b"h264");
            head.extend([0x80, 0, 0, 0, 0, 0, 0, 144, 0, 0, 1, 64]);
            stream.write_all(&head).await.unwrap();
            let mut rest = VIDEO;
            let mut first = true;
            while let Some((length, after)) = rest.split_at_checked(4) {
                let (length, flags) = (
                    u32::from_le_bytes(length.try_into().unwrap()),
                    if first { 0x40 } else { 0 },
                );
                let (unit, after) = after.split_at(length as usize);
                let mut packet = vec![flags, 0, 0, 0, 0, 0, 0, 0];
                packet.extend(length.to_be_bytes());
                packet.extend(unit);
                if stream.write_all(&packet).await.is_err() {
                    return;
                }
                (rest, first) = (after, false);
            }
            let _ = stream.read_u8().await;
        } else {
            let mut bytes = [0; 256];
            while let Ok(length @ 1..) = stream.read(&mut bytes).await {
                lock(&self.controls).extend(&bytes[..length]);
            }
        }
    }
}

// ---- the emulator's control interface ----

#[derive(Clone, PartialEq, Message)]
struct Rotation {
    #[prost(int32, tag = "1")]
    rotation: i32,
}

#[derive(Clone, PartialEq, Message)]
struct Format {
    #[prost(int32, tag = "1")]
    format: i32,
    #[prost(message, optional, tag = "2")]
    rotation: Option<Rotation>,
    #[prost(uint32, tag = "3")]
    width: u32,
    #[prost(uint32, tag = "4")]
    height: u32,
}

#[derive(Clone, PartialEq, Message)]
struct Image {
    #[prost(message, optional, tag = "1")]
    format: Option<Format>,
    #[prost(bytes = "bytes", tag = "4")]
    image: Bytes,
}

#[derive(Clone, PartialEq, Message)]
struct Touch {
    #[prost(int32, tag = "1")]
    x: i32,
    #[prost(int32, tag = "2")]
    y: i32,
    #[prost(int32, tag = "3")]
    identifier: i32,
    #[prost(int32, tag = "4")]
    pressure: i32,
}

#[derive(Clone, PartialEq, Message)]
struct TouchEvent {
    #[prost(message, repeated, tag = "1")]
    touches: Vec<Touch>,
}

#[derive(Clone, PartialEq, Message)]
struct KeyEvent {
    #[prost(int32, tag = "1")]
    code_type: i32,
    #[prost(int32, tag = "2")]
    event_type: i32,
    #[prost(int32, tag = "3")]
    key_code: i32,
    #[prost(string, tag = "4")]
    key: String,
    #[prost(string, tag = "5")]
    text: String,
}

#[derive(Clone, PartialEq, Message)]
struct Clip {
    #[prost(string, tag = "1")]
    text: String,
}

fn framed(message: &impl Message) -> Bytes {
    let mut bytes = BytesMut::new();
    bytes.put_u8(0);
    bytes.put_u32(u32::try_from(message.encoded_len()).unwrap());
    message.encode(&mut bytes).unwrap();
    bytes.freeze()
}

/// The screen as an emulator gives it: never larger than asked, and turned.
fn image(screen: Screen, format: &Format) -> Image {
    if format.format == 0 {
        let rotation = Some(Rotation {
            rotation: screen.held,
        });
        return Image {
            format: Some(Format {
                rotation,
                ..Format::default()
            }),
            image: Bytes::from_static(PNG),
        };
    }
    let (mut width, mut height) = (screen.width, screen.height);
    if screen.held % 2 == 1 {
        (width, height) = (height, width);
    }
    if format.width > 0 && (width > format.width || height > format.height) {
        let by_width = width * format.height >= height * format.width;
        (width, height) = if by_width {
            (format.width, height * format.width / width)
        } else {
            (width * format.height / height, format.height)
        };
    }
    Image {
        format: Some(Format {
            format: 2,
            rotation: Some(Rotation {
                rotation: screen.held,
            }),
            width,
            height,
        }),
        image: screen.color.repeat((width * height) as usize).into(),
    }
}

impl Fake {
    async fn control(self: Arc<Self>, listener: TcpListener) {
        // An emulator that ends takes its connections along.
        let mut connections = tokio::task::JoinSet::new();
        while let Ok((stream, _)) = listener.accept().await {
            let fake = Arc::clone(&self);
            connections.spawn(async move {
                let Ok(mut connection) = h2::server::handshake(stream).await else {
                    return;
                };
                while let Some(Ok((request, respond))) = connection.accept().await {
                    tokio::spawn(Arc::clone(&fake).called(request, respond));
                }
            });
        }
    }

    async fn called(
        self: Arc<Self>,
        request: http::Request<h2::RecvStream>,
        mut respond: h2::server::SendResponse<Bytes>,
    ) {
        let authorized = request
            .headers()
            .get("authorization")
            .is_some_and(|value| value == &format!("Bearer {TOKEN}"));
        let response = http::Response::builder().header("content-type", "application/grpc");
        if !authorized {
            let response = response.header("grpc-status", "16").body(()).unwrap();
            respond.send_response(response, true).unwrap();
            return;
        }
        let method = request.uri().path().rsplit('/').next().unwrap().to_owned();
        let mut body = request.into_body();
        let mut read = BytesMut::new();
        while let Some(Ok(bytes)) = body.data().await {
            read.extend_from_slice(&bytes);
        }
        let message = read.freeze().slice(5..);
        let Ok(mut out) = respond.send_response(response.body(()).unwrap(), false) else {
            return;
        };
        let log = |line: String| lock(&self.calls).push(line);
        match method.as_str() {
            "streamScreenshot" => {
                let format = Format::decode(message).unwrap();
                self.looks.fetch_add(1, Ordering::SeqCst);
                let mut screen = self.screen.subscribe();
                loop {
                    let now = *screen.borrow_and_update();
                    if out.send_data(framed(&image(now, &format)), false).is_err() {
                        break;
                    }
                    tokio::select! {
                        _ = screen.changed() => {}
                        _ = poll_fn(|context| out.poll_reset(context)) => break,
                    }
                }
                self.looks.fetch_sub(1, Ordering::SeqCst);
                return;
            }
            "getScreenshot" => {
                let format = Format::decode(message).unwrap();
                let image = image(*self.screen.borrow(), &format);
                let _ = out.send_data(framed(&image), false);
            }
            "sendTouch" => {
                for touch in TouchEvent::decode(message).unwrap().touches {
                    log(format!(
                        "touch {} {},{} {}",
                        touch.identifier, touch.x, touch.y, touch.pressure
                    ));
                }
                let _ = out.send_data(framed(&()), false);
            }
            "sendKey" => {
                let key = KeyEvent::decode(message).unwrap();
                log(format!(
                    "key {}{}{} {}",
                    key.key, key.text, key.key_code, key.event_type
                ));
                let _ = out.send_data(framed(&()), false);
            }
            "setClipboard" => {
                log(format!("clipboard {}", Clip::decode(message).unwrap().text));
                let _ = out.send_data(framed(&()), false);
            }
            other => panic!("{other}"),
        }
        let mut trailers = http::HeaderMap::new();
        trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
        let _ = out.send_trailers(trailers);
    }
}

pub fn started_with(folder: &Path) -> String {
    std::fs::read_to_string(folder.join("started")).unwrap()
}
