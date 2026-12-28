//! A server that only runs as the service takes a newer version when another computer asks, from
//! invented releases. The "newer version" is this one again, under another number.
#![cfg(debug_assertions)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/releases.rs"]
mod releases;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Folders, Program};
use peer::Peer;
use releases::{Answer, Releases};
use serde_json::{Value, json};
use vanish_client::CommandError;
use vanish_client::contracts::methods as m;

/// The secret of the key that a development build trusts.
const SECRET: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
const RELEASES: &str = "https://github.com/RusticStack/Vanish/releases/download";
const MANIFEST: &str = if cfg!(target_os = "linux") {
    "servers.json"
} else {
    "latest.json"
};
const ID: &str = if cfg!(target_os = "linux") {
    "dev.rusticstack.vanish.server"
} else {
    "dev.rusticstack.vanish"
};
fn archive_name() -> String {
    if cfg!(target_os = "linux") {
        format!(
            "VanishServer-99.0.0-linux-{}.tar.gz",
            std::env::consts::ARCH
        )
    } else {
        "Vanish-99.0.0-windows-x86_64.zip".to_owned()
    }
}
const PROGRAM: &str = if cfg!(windows) {
    "server/vanish.exe"
} else if cfg!(target_arch = "aarch64") {
    "server/linux-arm64/vanish"
} else {
    "server/linux-x64/vanish"
};

const APP: &str = if cfg!(windows) {
    "Vanish.exe"
} else {
    "Vanish"
};

/// A computer with an installed Vanish, in a folder with a space.
struct Computer {
    folders: Folders,
    releases: Releases,
    root: PathBuf,
}

impl Computer {
    fn new() -> Self {
        let folders = Folders::new();
        let root = folders.path("my programs").join("Vanish");
        let program = root.join(PROGRAM);
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_vanish"), program).unwrap();
        std::fs::write(root.join("version.txt"), "old").unwrap();
        Self {
            folders,
            releases: Releases::new(),
            root,
        }
    }

    /// As the service starts it.
    fn start(&self) -> Program {
        self.folders.start_with(|command| {
            let arguments: Vec<_> = command.get_args().map(ToOwned::to_owned).collect();
            let variables: Vec<_> = command
                .get_envs()
                .map(|(name, value)| (name.to_owned(), value.map(ToOwned::to_owned)))
                .collect();
            *command = std::process::Command::new(self.root.join(PROGRAM));
            command.args(arguments).arg("--service");
            command.current_dir(self.folders.path("home"));
            command.stdin(std::process::Stdio::null());
            for (name, value) in variables {
                match value {
                    Some(value) => command.env(name, value),
                    None => command.env_remove(name),
                };
            }
            command.env("VANISH_FAKE_RELEASES", self.releases.address());
        })
    }

    /// A release of version 99.0.0 with this server. Windows gets the complete package.
    fn publish(&self, server: &Path, change: impl FnOnce(&mut Value)) {
        let mut archive = tar::Builder::new(Vec::new());
        let program = format!("Vanish/{PROGRAM}");
        archive.append_path_with_name(server, program).unwrap();
        for (name, text) in [
            ("version.txt", "new"),
            (APP, "the app"),
            ("nsh/app.json", "{}"),
        ] {
            if cfg!(target_os = "linux") && name != "version.txt" {
                continue;
            }
            let mut header = tar::Header::new_ustar();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            let name = format!("Vanish/{name}");
            archive
                .append_data(&mut header, name, text.as_bytes())
                .unwrap();
        }
        let archive = archive.into_inner().unwrap();
        let system = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let name = archive_name();
        let mut manifest = json!({
            "id": ID,
            "version": "99.0.0",
            "platforms": { system: {
                "url": format!("{RELEASES}/vanish-99.0.0/{name}"),
                "sha256": nsh_updater::sha256(&archive),
                "size": archive.len(),
            } },
        });
        self.offer(&name, archive);
        self.sign(&manifest);
        change(&mut manifest);
        self.offer(MANIFEST, manifest.to_string().into_bytes());
    }

    fn sign(&self, manifest: &Value) {
        let signature = nsh_updater::sign(SECRET, manifest.to_string().as_bytes()).unwrap();
        self.offer(&format!("{MANIFEST}.sig"), signature.into_bytes());
    }

    fn offer(&self, name: &str, bytes: Vec<u8>) {
        self.releases
            .publish("vanish-99.0.0", name, Answer::Bytes(bytes));
    }

    fn version(&self) -> String {
        std::fs::read_to_string(self.root.join("version.txt")).unwrap()
    }
}

fn wait(what: &str, mut is_so: impl FnMut() -> bool) {
    let began = Instant::now();
    while !is_so() {
        assert!(began.elapsed() < Duration::from_secs(120), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn update(peer: &Peer, version: &str) -> Result<Value, CommandError> {
    peer.call::<m::ServerUpdateItself>(json!({ "version": version }))
}

fn can_update(peer: &Peer) -> bool {
    let server = peer.client.server(&peer.key).unwrap();
    server
        .config
        .as_ref()
        .unwrap()
        .environment
        .capabilities
        .updates_itself
}

#[test]
fn a_newer_version_takes_over() {
    let computer = Computer::new();
    computer.publish(Path::new(env!("CARGO_BIN_EXE_vanish")), |_| {});
    let mut program = computer.start();
    let peer = Peer::connect(&program);
    assert!(can_update(&peer));
    peer.create_project(&computer.folders.path("project"));
    peer.create_chat("bench-stream");
    peer.say("Work");
    let run = || {
        let chat = peer.call::<m::GetThreadProjection>(json!({ "threadId": "thread-one" }));
        chat.unwrap()["runs"][0].clone()
    };
    wait("no agent works", || run()["status"] == "running");
    // The programs of an idle Claude run until the server has ended.
    #[cfg(windows)]
    let idle = {
        use std::os::windows::fs::OpenOptionsExt as _;
        let claude = computer.root.join("server/claude");
        std::fs::create_dir(&claude).unwrap();
        std::fs::write(claude.join("node.exe"), "").unwrap();
        let mut used = std::fs::OpenOptions::new();
        used.read(true)
            .share_mode(1)
            .open(claude.join("node.exe"))
            .unwrap()
    };

    let done = std::thread::scope(|scope| {
        let done = scope.spawn(|| update(&peer, "99.0.0"));
        let folder = computer.folders.path("data/userdata/update");
        wait("nothing is prepared", || folder.exists());
        wait("it is not ready", || !folder.exists());
        // It is, and the agent still works.
        assert_eq!(run()["status"], "running");
        assert_eq!(computer.version(), "old");
        peer.call::<m::DispatchCommand>(json!({
            "type": "run.interrupt",
            "commandId": "command:stop",
            "threadId": "thread-one",
            "runId": run()["id"],
            "holdQueue": true,
        }))
        .unwrap();
        done.join().unwrap()
    });
    // The end of the connection may be faster than the answer.
    assert!(
        matches!(done, Ok(_) | Err(CommandError::ConnectionLost)),
        "{done:?}"
    );
    #[cfg(windows)]
    drop(idle);
    // Not 0, or the service would leave it at that.
    assert_eq!(program.child.wait().unwrap().code(), Some(4));
    assert_eq!(computer.version(), "new");
    // Only the server was there.
    assert!(!computer.root.join(APP).exists());
    assert!(!computer.root.join("nsh").exists());

    let program = computer.start();
    let peer = Peer::connect(&program);
    assert!(can_update(&peer));
    assert!(!computer.folders.path("data/userdata/update").exists());
    let left = std::fs::read_dir(computer.root.join(PROGRAM).parent().unwrap()).unwrap();
    assert_eq!(left.count(), 1);
    program.end();
}

#[test]
fn what_is_not_ours_not_newer_or_does_not_run_changes_nothing() {
    let computer = Computer::new();
    let this = Path::new(env!("CARGO_BIN_EXE_vanish"));
    let program = computer.start();
    let peer = Peer::connect(&program);
    let refused = |version: &str, why: &str| {
        let error = update(&peer, version).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
        assert_eq!(computer.version(), "old");
    };

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        let mut open = std::fs::OpenOptions::new();
        let app = computer.root.join(APP);
        let _app = open
            .write(true)
            .create(true)
            .share_mode(1)
            .open(app)
            .unwrap();
        refused("99.0.0", "Vanish is open there");
    }
    refused("0.0.1", "is not newer");
    refused(env!("CARGO_PKG_VERSION"), "is not newer");
    refused("../../99.0.0", "is not newer");
    refused("99.0.0", "GitHub has no version 99.0.0 of Vanish.");
    computer.publish(this, |manifest| manifest["notes"] = "Changed later".into());
    refused("99.0.0", "signature does not match");
    let other = json!({ "id": "com.example.other", "version": "99.0.0", "platforms": {} });
    computer.sign(&other);
    computer.offer(MANIFEST, other.to_string().into_bytes());
    refused("99.0.0", "is something else");
    computer.publish(this, |_| {});
    computer.offer(&archive_name(), b"another file".to_vec());
    refused("99.0.0", "the manifest says");

    // It is signed, but it does not start here.
    let broken = computer.folders.path("broken");
    std::fs::write(&broken, "no program").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&broken, executable).unwrap();
    }
    computer.publish(&broken, |_| {});
    refused("99.0.0", "does not work on");
    assert!(peer.call::<m::ServerGetQuitEffects>(json!({})).is_ok());
    program.end();

    // Nobody would start it again without the service.
    let alone = computer.folders.start();
    assert!(!can_update(&Peer::connect(&alone)));
    alone.end();
}

#[test]
fn deployment_checks_the_tag_platform_signature_and_whole_archive_before_replacing_the_cache() {
    let releases = Releases::new();
    let cache = tempfile::Builder::new()
        .prefix("deployment cache ")
        .tempdir()
        .unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let tag = format!("vanish-{version}");
    let get = |wanted: &str, platform: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_vanish"))
            .arg("deployment")
            .arg(cache.path())
            .args([wanted, platform])
            .env("VANISH_FAKE_RELEASES", releases.address())
            .env("VANISH_HOME", cache.path().join("home"))
            .env("VANISH_REPLAY", "1")
            .output()
            .unwrap()
    };
    assert!(!get("99.0.0", "linux-arm64").status.success());
    assert!(!get(version, "../x64").status.success());
    assert!(releases.asked().is_empty());

    for (platform, arch) in [("linux-x64", "x86_64"), ("linux-arm64", "aarch64")] {
        let mut archive = tar::Builder::new(Vec::new());
        for file in ["vanish", "claude.tar.zst"] {
            let mut header = tar::Header::new_ustar();
            header.set_mode(0o755);
            header.set_size(platform.len() as u64);
            archive
                .append_data(
                    &mut header,
                    format!("Vanish/server/{platform}/{file}"),
                    platform.as_bytes(),
                )
                .unwrap();
        }
        let archive = archive.into_inner().unwrap();
        let name = format!("VanishServer-{version}-linux-{arch}.tar.gz");
        let key = format!("linux-{arch}");
        let manifest = json!({
            "id": "dev.rusticstack.vanish.server",
            "version": version,
            "platforms": { (key.clone()): {
                "url": format!("{RELEASES}/{tag}/{name}"),
                "sha256": nsh_updater::sha256(&archive),
                "size": archive.len(),
            } },
        });
        let offer = |value: &Value| {
            let bytes = value.to_string().into_bytes();
            let sig = nsh_updater::sign(SECRET, &bytes).unwrap();
            releases.publish(&tag, "servers.json", Answer::Bytes(bytes));
            releases.publish(&tag, "servers.json.sig", Answer::Bytes(sig.into_bytes()));
        };
        let folder = cache.path().join(version).join(platform);
        let installed = folder.join("Vanish/server").join(platform);
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::write(installed.join("vanish"), "previous").unwrap();
        let refused = || {
            assert!(!get(version, platform).status.success());
            assert_eq!(
                std::fs::read_to_string(installed.join("vanish")).unwrap(),
                "previous"
            );
            assert!(!folder.join("archive").exists());
        };
        releases.publish(&tag, &name, Answer::Bytes(archive.clone()));
        let mut wrong = manifest.clone();
        wrong["version"] = "99.0.0".into();
        offer(&wrong);
        refused();
        let mut wrong = manifest.clone();
        wrong["platforms"][&key]["url"] = format!("{RELEASES}/vanish-99.0.0/{name}").into();
        offer(&wrong);
        refused();
        offer(&manifest);
        releases.publish(&tag, "servers.json.sig", Answer::Bytes(b"bad".to_vec()));
        refused();
        offer(&manifest);
        releases.publish(
            &tag,
            &name,
            Answer::CutOff(archive[..100].to_vec(), archive.len() - 100),
        );
        refused();
        releases.publish(&tag, &name, Answer::Bytes(archive));
        let done = get(version, platform);
        assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stderr)
        );
        for file in ["vanish", "claude.tar.zst"] {
            assert_eq!(
                std::fs::read_to_string(installed.join(file)).unwrap(),
                platform
            );
        }
        assert!(!folder.join("archive").exists());
    }
    assert!(
        !releases
            .asked()
            .iter()
            .any(|head| head.contains("/latest/"))
    );
}
