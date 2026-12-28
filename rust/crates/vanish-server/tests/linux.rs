//! The server as it runs on a Linux computer reached over SSH: behind a socket file, started by
//! something that knows no login shell, ended by a signal.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/fakes.rs"]
mod fakes;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::collections::HashMap;
use std::io::copy;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::{Folders, Program};
use peer::Peer;
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};

fn wait<T>(what: &str, limit: Duration, mut look: impl FnMut() -> Option<T>) -> T {
    let began = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(began.elapsed() < limit, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What `ssh -L` does: a port here whose connections end at the socket file there.
fn forward(socket: PathBuf) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for here in listener.incoming() {
            let (here, there) = (here.unwrap(), UnixStream::connect(&socket).unwrap());
            let (mut from, mut to) = (there.try_clone().unwrap(), here.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = copy(&mut from, &mut to);
                let _ = to.shutdown(Shutdown::Both);
            });
            std::thread::spawn(move || {
                let (mut here, mut there): (TcpStream, UnixStream) = (here, there);
                let _ = copy(&mut here, &mut there);
                let _ = there.shutdown(Shutdown::Both);
            });
        }
    });
    port
}

/// Every process whose command line names this folder. A question to systemd ends by itself, and is
/// here only because `without_vendors` links to its program from the folder.
fn processes_of(folder: &Path) -> Vec<String> {
    let folder = folder.to_str().unwrap();
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|entry| std::fs::read(entry.ok()?.path().join("cmdline")).ok())
        .map(|line| String::from_utf8_lossy(&line).replace('\0', " "))
        .filter(|line| line.contains(folder) && !line.contains("systemctl --user show"))
        .collect()
}

fn end_with_sigterm(child: &mut Child) -> Duration {
    let began = Instant::now();
    let pid = Pid::from_raw(i32::try_from(child.id()).unwrap()).unwrap();
    kill_process(pid, Signal::TERM).unwrap();
    while child.try_wait().unwrap().is_none() {
        assert!(began.elapsed() < Duration::from_secs(20), "still running");
        std::thread::sleep(Duration::from_millis(5));
    }
    began.elapsed()
}

#[test]
fn an_agent_behind_a_socket_file_uses_the_tools_and_sigterm_leaves_nothing() {
    let folders = Folders::new();
    let (socket, log) = (folders.path("server.sock"), folders.path("log"));
    fakes::install_vendors(folders.root.path(), &log);
    let child = folders
        .command(&["serve", "--socket", socket.to_str().unwrap()])
        .arg("--base-dir")
        .arg(folders.path("data"))
        .env_remove("VANISH_REPLAY")
        .env("VANISH_FAKE_PROGRAMS", folders.root.path())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut program = Program {
        child,
        port: 0,
        started_in: Duration::ZERO,
    };
    wait("no socket", Duration::from_secs(60), || {
        UnixStream::connect(&socket).ok()
    });
    let mode = std::fs::metadata(&socket).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    program.port = forward(socket.clone());
    let peer = Peer::connect(&program);
    peer.create_project(&folders.path("project"));
    peer.create_chat_with(&json!({ "instanceId": "codex", "model": "gpt-test" }));
    peer.say("Give this to claudeAgent");
    let used = wait("no tool was used", Duration::from_secs(120), || {
        let log = std::fs::read_to_string(&log).unwrap();
        let mut entries = log
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok());
        entries.find(|entry| entry["method"] == "delegate_task")
    });
    assert_eq!(used["status"], "ended with 0");
    let answer: Value = serde_json::from_str(used["answer"].as_str().unwrap()).unwrap();
    let is_error = answer["result"]["isError"].as_bool().unwrap_or(false);
    assert!(!is_error, "{answer}");
    assert!(
        answer["result"]["content"][0]["text"].is_string(),
        "{answer}"
    );

    // The agent's turn is still open.
    assert!(processes_of(folders.root.path()).len() > 1);
    // What vanish-ssh asks before it starts a newer server: this one stays until the turn is over.
    let socket_name = socket.to_str().unwrap();
    let ask = || folders.command(&["end-when-idle", socket_name]).status();
    assert!(ask().unwrap().success());
    std::thread::sleep(Duration::from_secs(1));
    assert!(program.child.try_wait().unwrap().is_none());
    let took = end_with_sigterm(&mut program.child);
    println!("ended after {took:?}");
    assert!(
        took < Duration::from_secs(10),
        "vanish-ssh gives up after 10 s, this took {took:?}"
    );
    assert!(!socket.exists());
    assert!(!ask().unwrap().success(), "nobody is there to be asked");
    assert_eq!(processes_of(folders.root.path()), Vec::<String>::new());
}

fn environment(pid: u32) -> HashMap<String, String> {
    let text = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    String::from_utf8_lossy(&text)
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// As systemd or a desktop starts it, with a profile that prints, leaves a program running that
/// holds the output open, and ends early for shells without a person.
#[test]
fn a_server_gets_what_the_login_shell_knows() {
    let folders = Folders::new();
    let home = folders.path("home");
    let tools = home.join("tools");
    std::fs::create_dir(&tools).unwrap();
    std::fs::write(home.join(".bash_profile"), ". ~/.bashrc\n").unwrap();
    let profile = "case $- in *i*) ;; *) return ;; esac\necho Welcome\nsleep 5 &\n\
        export PATH=\"$HOME/tools:$PATH\" NOTES_TOKEN='a b' LANG=changed\n";
    std::fs::write(home.join(".bashrc"), profile).unwrap();
    let link = folders.path("vanish by another name");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_vanish"), &link).unwrap();
    let mut child = Command::new(&link)
        .args(["serve", "--port", "0", "--stop-with-parent", "--base-dir"])
        .arg(folders.path("data"))
        .env_clear()
        .envs([
            ("HOME", home.to_str().unwrap()),
            ("PATH", "/mine:/usr/bin:/bin"),
        ])
        .envs([
            ("LANG", "C.UTF-8"),
            ("SHELL", "/bin/bash"),
            ("VANISH_REPLAY", "1"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let state = folders.path("data").join("userdata/server-runtime.json");
    let state = wait("no address", Duration::from_secs(60), || {
        let text = std::fs::read_to_string(&state).ok()?;
        serde_json::from_str::<Value>(&text).ok()
    });
    assert_eq!(state["pid"], pid, "it goes on as the same process");
    let found = environment(pid);
    let folders_found: Vec<&str> = found["PATH"].split(':').collect();
    assert_eq!(folders_found[0], tools.to_str().unwrap());
    assert!(folders_found.contains(&"/mine"), "{folders_found:?}");
    assert_eq!(found["NOTES_TOKEN"], "a b");
    assert_eq!(found["LANG"], "C.UTF-8", "what was set already stays");
    // vanish-ssh finds its server by the name it was started with.
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap();
    assert!(line.starts_with(format!("{}\0serve\0", link.display()).as_bytes()));

    assert!(child.try_wait().unwrap().is_none());
    drop(child.stdin.take());
    wait(
        "its standard input was lost",
        Duration::from_secs(20),
        || child.try_wait().unwrap(),
    );
}
