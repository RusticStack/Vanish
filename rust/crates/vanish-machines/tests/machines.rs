//! The list and its commands, without Tailscale, ssh or another computer: the programs named here
//! do not exist.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use vanish_machines::{
    HopResult, LOCAL, MachineError, MachineKind, Machines, Options, ServerBinaries, SshOptions,
    SshTarget, TailscalePhase, Way,
};

struct Unpark(std::thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn wait<T>(answer: impl Future<Output = T>) -> T {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut answer = pin!(answer);
    loop {
        if let Poll::Ready(value) = answer.as_mut().poll(&mut Context::from_waker(&waker)) {
            return value;
        }
        std::thread::park_timeout(Duration::from_secs(20));
    }
}

fn start(folder: &Path) -> (Machines, Receiver<()>) {
    start_with(folder, None)
}

/// With the server program for Linux, the WSL distributions of this computer are listed too.
fn start_with(folder: &Path, linux: Option<PathBuf>) -> (Machines, Receiver<()>) {
    let (changed, changes) = channel();
    let wsl = linux.is_some();
    let machines = Machines::start(Options {
        file: folder.join("machines.json"),
        binaries: ServerBinaries {
            version: "0.1.0".to_owned(),
            linux_x64: linux,
            linux_arm64: None,
        },
        ssh: SshOptions {
            program: folder.join("no-ssh"),
            ..SshOptions::default()
        },
        askpass: None,
        home: Some(folder.to_owned()),
        tailscale: Some(folder.join("no-tailscale")),
        wsl,
        on_change: Box::new(move || {
            let _ = changed.send(());
        }),
    })
    .unwrap();
    (machines, changes)
}

#[test]
fn this_computer_is_always_there_and_keeps_its_name() {
    let folder = tempfile::tempdir().unwrap();
    {
        let (machines, changes) = start(folder.path());
        changes.recv_timeout(Duration::from_secs(20)).unwrap();
        let first = machines.snapshot();
        assert_eq!(first.machines.len(), 1);
        assert_eq!(first.machines[0].label, "This computer");
        wait(machines.rename(LOCAL.to_owned(), " Desk ".to_owned())).unwrap();
        wait(machines.set_enabled(LOCAL.to_owned(), false)).unwrap();
        wait(machines.set_weight(LOCAL.to_owned(), 100)).unwrap();
        wait(machines.set_load_balancing(true)).unwrap();
        assert!(matches!(
            wait(machines.remove(LOCAL.to_owned(), false)),
            Err(MachineError::NotSsh)
        ));
    }
    let (machines, changes) = start(folder.path());
    changes.recv_timeout(Duration::from_secs(20)).unwrap();
    let again = machines.snapshot();
    let desk = &again.machines[0];
    assert_eq!(
        (desk.label.as_str(), desk.weight, desk.enabled),
        ("Desk", 100, true)
    );
    assert!(again.load_balancing);
}

#[test]
fn a_saved_server_says_what_is_wrong_and_can_be_switched_off() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("machines.json"),
        r#"{"version":1,"launcherId":"0123456789abcdef0123456789abcdef","machines":[
            {"id":"ssh-1","kind":"ssh","target":{"alias":"build","hostname":"build.example",
             "username":"ada","port":2222}}]}"#,
    )
    .unwrap();
    let (machines, changes) = start(folder.path());
    let failed = loop {
        let snapshot = machines.snapshot();
        let build = snapshot.machines.iter().find(|row| row.id == "ssh-1");
        if let Some(Way::Failed(diagnosis)) = build.map(|row| row.way.clone()) {
            assert_eq!(build.unwrap().kind, MachineKind::Ssh);
            break diagnosis;
        }
        changes.recv_timeout(Duration::from_secs(20)).unwrap();
    };
    assert_eq!(failed.headline, "This computer has no ssh program.");
    assert_eq!(failed.hops[0].result, HopResult::Failed);

    let twice = SshTarget::parse("build", "ada", "2222").unwrap();
    assert!(matches!(
        wait(machines.add_ssh(twice, String::new())),
        Err(MachineError::Known(label)) if label == "build"
    ));
    wait(machines.set_enabled("ssh-1".to_owned(), false)).unwrap();
    assert_eq!(machines.snapshot().machines[1].way, Way::Off);
    wait(machines.remove("ssh-1".to_owned(), false)).unwrap();
    assert_eq!(machines.snapshot().machines.len(), 1);
}

#[test]
fn a_server_from_elsewhere_is_kept_once_and_stays_off() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join(".ssh")).unwrap();
    std::fs::write(
        folder.path().join(".ssh/config"),
        "Host build\n  HostName build.example\n  User ada\n",
    )
    .unwrap();
    let (machines, _changes) = start(folder.path());
    let save = |alias: &str, host: &str, user: &str, port: &str| {
        let mut target = SshTarget::parse(host, user, port).unwrap();
        target.alias = alias.to_owned();
        wait(machines.save_ssh(target, "Attic".to_owned())).unwrap()
    };
    let (build, added) = save("build", "build.example", "ada", "");
    assert!(added);
    let row = machines.snapshot().machines[1].clone();
    assert_eq!((row.label.as_str(), &row.way), ("Attic", &Way::Off));
    assert_eq!(row.address, "ada@build.example");
    // ssh is given the name from its config, so that what stands there applies.
    let kept = std::fs::read_to_string(folder.path().join("machines.json")).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(kept["machines"][1]["target"]["alias"], "build");

    assert_eq!(
        save("build", "build.example", "", ""),
        (build.clone(), false)
    );
    assert_eq!(save("other", "BUILD.example", "ada", "22"), (build, false));
    // An alias ssh does not know is only a name; another user is another server.
    let (_, added) = save("My server", "build.example", "root", "");
    assert!(added);
    assert_eq!(
        machines.snapshot().machines[2].address,
        "root@build.example"
    );
}

#[test]
fn a_list_that_cannot_be_read_is_not_overwritten() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("machines.json");
    for text in [
        "{ broken",
        r#"{"version":1,"launcherId":"bad","machines":[]}"#,
    ] {
        std::fs::write(&file, text).unwrap();
        let (machines, changes) = start(folder.path());
        // Even a command sent before the list is ready must respect a failed read.
        let rename = machines.rename(LOCAL.to_owned(), "Desk".to_owned());
        changes.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(machines.snapshot().error.is_some());
        assert!(wait(rename).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
}

#[test]
fn a_computer_without_tailscale_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let (machines, _changes) = start(folder.path());
    assert_eq!(machines.snapshot().tailscale, None);
    wait(machines.refresh()).unwrap();
    assert_eq!(
        machines.snapshot().tailscale,
        Some((TailscalePhase::Missing, None))
    );
}

/// In a distribution that is there for such tests, see `vanish-ssh/tests/real_wsl.rs`.
#[test]
#[ignore = "needs VANISH_TEST_DISTRIBUTION and VANISH_SERVER_BIN"]
fn a_distribution_is_off_until_it_is_chosen() {
    let name = std::env::var("VANISH_TEST_DISTRIBUTION").unwrap();
    let program = PathBuf::from(std::env::var_os("VANISH_SERVER_BIN").unwrap());
    let folder = tempfile::tempdir().unwrap();
    let until = |machines: &Machines, changes: &Receiver<()>, wanted: &Way| {
        loop {
            let snapshot = machines.snapshot();
            let row = snapshot
                .machines
                .iter()
                .find(|row| row.kind == MachineKind::Wsl && row.address == name);
            if let Some(row) = row.filter(|row| row.way == *wanted) {
                return row.clone();
            }
            println!("{:?}", row.map(|row| row.way.clone()));
            changes.recv_timeout(Duration::from_secs(120)).unwrap();
        }
    };
    let (machines, changes) = start_with(folder.path(), Some(program.clone()));
    let row = until(&machines, &changes, &Way::Off);
    assert!(!row.enabled && row.url.is_none());
    assert!(
        !folder.path().join("machines.json").exists(),
        "nobody chose"
    );

    wait(machines.set_enabled(row.id.clone(), true)).unwrap();
    let row = until(&machines, &changes, &Way::Open);
    assert!(row.managed && row.url.unwrap().starts_with("ws://127.0.0.1:"));
    assert_eq!(row.version.as_deref(), Some("0.1.0"));
    drop(machines);

    // The next start of the app opens the way by itself, also when quitting ended the server.
    let pid = || {
        let script = "cat ~/.vanish/ssh/pid 2>/dev/null || true";
        let read = std::process::Command::new("wsl.exe")
            .args(["-d", &name, "--exec", "sh", "-c", script])
            .output()
            .unwrap();
        String::from_utf8(read.stdout).unwrap()
    };
    let first = pid();
    let (machines, changes) = start_with(folder.path(), Some(program.clone()));
    let row = until(&machines, &changes, &Way::Open);
    assert!(!first.is_empty() && pid() == first, "it went on");
    wait(machines.end(row.id)).unwrap();
    assert_eq!(pid(), "", "it ended");
    drop(machines);
    let (machines, changes) = start_with(folder.path(), Some(program));
    let row = until(&machines, &changes, &Way::Open);
    wait(machines.remove(row.id.clone(), true)).unwrap();
    assert!(!until(&machines, &changes, &Way::Off).enabled);
}
