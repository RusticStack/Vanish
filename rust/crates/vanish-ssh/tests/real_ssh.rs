//! The system's `ssh` against an OpenSSH server in WSL (tests/wsl/sshd.sh), with keys made for the
//! run, in temporary folders. Nothing of the user's `~/.ssh` is read: the client gets `-F` with its
//! own known_hosts, keys and no agent.
//!
//! `cargo test --release --test real_ssh -- --ignored --nocapture`
//! `VANISH_TEST_SSH` picks another client, such as Git's `usr\bin\ssh.exe`.

// Helpers of an integration test are not `#[test]` functions, which clippy.toml exempts.
#![allow(clippy::unwrap_used)]
#![cfg(windows)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch};
use vanish_ssh::{
    Askpass, Connection, Endpoint, PasswordPrompt, ServerBinaries, ServerInstall, SshError,
    SshOptions, SshServers, SshTarget, Stopped, TunnelState,
};

const PASSWORD: &str = "correct horse battery";
const PASSPHRASE: &str = "open sesame";

fn wsl(args: &[&str]) -> String {
    let output = Command::new("wsl.exe")
        .arg("-e")
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn wsl_path(path: &Path) -> String {
    wsl(&["wslpath", "-a", path.to_str().unwrap()])
}

struct Sshd {
    process: Child,
    /// Closing it stops the server and removes its folder.
    input: Option<ChildStdin>,
    folder: String,
    host_key: String,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        drop(self.input.take());
        let _ = self.process.wait();
    }
}

impl Sshd {
    fn start(input: &Path, port: u16) -> Self {
        let script = input.join("sshd.sh");
        let text = include_str!("wsl/sshd.sh").replace('\r', "");
        std::fs::write(&script, text).unwrap();
        let mut process = Command::new("wsl.exe")
            .args([
                "-e",
                "sh",
                &wsl_path(&script),
                &wsl_path(input),
                &port.to_string(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = process.stdin.take();
        let mut line = String::new();
        BufReader::new(process.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let mut words = line.trim().splitn(3, ' ');
        assert_eq!(
            words.next(),
            Some("ready"),
            "the test server did not start: {line}"
        );
        let folder = words.next().unwrap().to_owned();
        let host_key = words.next().unwrap().to_owned();
        Self {
            process,
            input: stdin,
            folder,
            host_key,
        }
    }

    /// A command as root in WSL, for looking at what the client did there.
    fn sh(&self, script: &str) -> String {
        // The home's name is awkward on purpose; the pattern finds it.
        wsl(&[
            "sh",
            "-c",
            &format!("cd \"{}\"/home* && {script}", self.folder),
        ])
    }
}

struct Client {
    program: PathBuf,
    dir: tempfile::TempDir,
    port: u16,
}

impl Client {
    fn path(&self, name: &str) -> String {
        self.dir
            .path()
            .join(name)
            .display()
            .to_string()
            .replace('\\', "/")
    }

    fn key(&self, name: &str, passphrase: &str) -> String {
        let status = Command::new(r"C:\Windows\System32\OpenSSH\ssh-keygen.exe")
            .args([
                "-q",
                "-t",
                "ed25519",
                "-N",
                passphrase,
                "-C",
                "throwaway",
                "-f",
            ])
            .arg(self.dir.path().join(name))
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::read_to_string(self.dir.path().join(format!("{name}.pub"))).unwrap()
    }

    fn write_config(&self) {
        let host = |alias: &str, rest: &str| {
            format!(
                "Host {alias}\n  HostName 127.0.0.1\n  Port {}\n  User vtest\n{rest}",
                self.port
            )
        };
        let config = [
            host(
                "plain",
                &format!("  IdentityFile \"{}\"\n", self.path("key")),
            ),
            host(
                "locked",
                &format!("  IdentityFile \"{}\"\n", self.path("locked")),
            ),
            host("typed", "  PubkeyAuthentication no\n"),
            "Host refused\n  HostName 127.0.0.1\n  Port 1\n".to_owned(),
            format!(
                "Host other\n  HostName 127.0.0.1\n  Port {}\n  User vother\n  IdentityFile \"{}\"\n",
                self.port,
                self.path("key")
            ),
            format!(
                "Host *\n  IdentitiesOnly yes\n  IdentityAgent none\n  UserKnownHostsFile \"{}\"\n  \
                 GlobalKnownHostsFile \"{}\"\n  StrictHostKeyChecking ask\n",
                self.path("known_hosts"),
                self.path("no_known_hosts"),
            ),
        ];
        std::fs::write(self.dir.path().join("config"), config.join("")).unwrap();
    }

    fn trust(&self, host_key: &str) {
        let line = format!("[127.0.0.1]:{} {host_key}\n", self.port);
        std::fs::write(self.dir.path().join("known_hosts"), line).unwrap();
    }

    fn servers(&self, version: &str) -> (SshServers, mpsc::Receiver<PasswordPrompt>) {
        let (sender, prompts) = mpsc::channel(4);
        // Installed apps live in folders with spaces in their names.
        let helper = self.dir.path().join("ask pass");
        std::fs::create_dir_all(&helper).unwrap();
        let helper = helper.join("vanish-ssh-askpass.exe");
        std::fs::copy(env!("CARGO_BIN_EXE_vanish-ssh-askpass"), &helper).unwrap();
        let options = SshOptions {
            program: self.program.clone(),
            config_file: Some(self.dir.path().join("config")),
            askpass: Some(Askpass {
                program: helper,
                prompts: sender,
            }),
            ..SshOptions::default()
        };
        let program = self.dir.path().join(format!("server-{version}"));
        let text = include_str!("wsl/stand-in-server")
            .replace('\r', "")
            .replace("@VERSION@", version);
        std::fs::write(&program, text).unwrap();
        let install = ServerInstall {
            binaries: ServerBinaries {
                version: version.to_owned(),
                linux_x64: Some(program),
                linux_arm64: None,
            },
            launcher_id: Some("00112233445566778899aabbccddeeff".to_owned()),
        };
        (SshServers::new(options, install).unwrap(), prompts)
    }
}

fn target(alias: &str) -> SshTarget {
    SshTarget::parse(alias, "", "").unwrap()
}

/// What the stand-in answers through the tunnel.
async fn ask(connection: &Connection) -> Value {
    let port = connection.local_port();
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let request = format!(
        "GET /.well-known/vanish/environment HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nx-vanish-app: test\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap()
}

async fn until(state: &mut watch::Receiver<TunnelState>, connected: bool) {
    let wanted = |state: &TunnelState| matches!(state, TunnelState::Connected(_)) == connected;
    tokio::time::timeout(Duration::from_secs(90), state.wait_for(wanted))
        .await
        .unwrap()
        .unwrap();
}

/// How many TCP ports the test user listens on.
const LISTENING_PORTS: &str =
    r#"cat /proc/net/tcp /proc/net/tcp6 | awk '$4=="0A" && $8==4321' | wc -l"#;

/// Tries the server's socket as the account `uid`.
fn connect_as(sshd: &Sshd, uid: u32) -> String {
    let python = r#"import socket,sys
try:
    socket.socket(socket.AF_UNIX).connect(sys.argv[1]); print("connected")
except OSError as error:
    print(type(error).__name__)"#;
    sshd.sh(&format!(
        "p=\"$PWD/.vanish/ssh/server.sock\"; cd / && setpriv --reuid={uid} --regid={uid} --clear-groups \
         python3 -c '{python}' \"$p\""
    ))
}

/// A number for each `ssh` process this test started.
fn ssh_processes(value: &str) -> Vec<f64> {
    let script = format!(
        "Get-CimInstance Win32_Process -Filter \"ParentProcessId={}\" | Where-Object Name -eq 'ssh.exe' | ForEach-Object {{ {value} }}",
        std::process::id()
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().replace(',', ".").parse().ok())
        .collect()
}

/// Working sets in KiB.
fn ssh_memory() -> Vec<f64> {
    ssh_processes("[int]($_.WorkingSetSize / 1KB)")
}

fn ssh_cpu() -> f64 {
    ssh_processes("($_.KernelModeTime + $_.UserModeTime) / 1e7")
        .iter()
        .sum()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs WSL; see the module comment"]
async fn real_ssh_against_an_openssh_server_in_wsl() {
    let program = std::env::var_os("VANISH_TEST_SSH").map_or_else(
        || PathBuf::from(r"C:\Windows\System32\OpenSSH\ssh.exe"),
        PathBuf::from,
    );
    let banner = Command::new(&program).arg("-V").output().unwrap();
    println!("client: {}", String::from_utf8_lossy(&banner.stderr).trim());

    let free = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let client = Client {
        program,
        dir: tempfile::tempdir().unwrap(),
        port,
    };
    let keys = client.key("key", "") + &client.key("locked", PASSPHRASE);
    std::fs::File::create(client.dir.path().join("authorized_keys"))
        .unwrap()
        .write_all(keys.replace('\r', "").as_bytes())
        .unwrap();
    std::fs::write(client.dir.path().join("password"), PASSWORD).unwrap();
    client.write_config();
    let sshd = Sshd::start(client.dir.path(), port);
    let plain = target("plain");

    // Clear reasons.
    let (servers, _prompts) = client.servers("1.1.0");
    let unknown = servers.test(&plain).await.unwrap_err();
    assert!(
        matches!(unknown, SshError::HostKeyUnknown(_)),
        "{unknown:?}"
    );
    let other = std::fs::read_to_string(client.dir.path().join("key.pub")).unwrap();
    client.trust(other.trim());
    let changed = servers.test(&plain).await.unwrap_err();
    assert!(
        matches!(changed, SshError::HostKeyChanged(_)),
        "{changed:?}"
    );
    client.trust(&sshd.host_key);
    let refused = servers.test(&target("refused")).await.unwrap_err();
    assert!(matches!(refused, SshError::Unreachable(_)), "{refused:?}");
    let resolved = servers.resolve("plain").await;
    assert_eq!(resolved.to_string(), format!("vtest@127.0.0.1:{port}"));
    let probe = servers.test(&plain).await.unwrap();
    assert_eq!(probe.server, None, "{probe:?}");
    println!("platform: {:?}", probe.platform);

    // Install, start, tunnel.
    let started = Instant::now();
    let connection = servers.connect(&plain).await.unwrap();
    println!("first connect (install and start): {:?}", started.elapsed());
    let first = ask(&connection).await;
    assert_eq!(first["version"], "1.1.0");
    println!("tunnel ssh working set: {:?} KiB", ssh_memory());
    assert_eq!(ssh_memory().len(), 1, "one helper process per server");
    let before = ssh_cpu();
    tokio::time::sleep(Duration::from_secs(40)).await;
    println!(
        "idle tunnel, 40 s: ssh used {:.3} s of CPU",
        ssh_cpu() - before
    );
    let installed = "ls .vanish/server/versions";
    assert_eq!(sshd.sh(installed), "1.1.0");
    let modes = "stat -c %a .vanish/server/versions/1.1.0/vanish-server .vanish/ssh .vanish/ssh/server.sock";
    assert_eq!(sshd.sh(modes), "700\n700\n600");

    // No port on the host, and no other account of it gets in.
    assert_eq!(sshd.sh(LISTENING_PORTS), "0");
    println!("socket: {}/.vanish/ssh/server.sock", sshd.sh("pwd"));
    assert_eq!(connect_as(&sshd, 4321), "connected");
    assert_eq!(connect_as(&sshd, 4322), "PermissionError");
    // Not only because of the folders: the socket itself lets nobody else in.
    sshd.sh("chmod 755 . .vanish .vanish/ssh");
    assert_eq!(connect_as(&sshd, 4322), "PermissionError");
    sshd.sh("chmod 700 .vanish .vanish/ssh");

    // The server outlives the connection.
    let started = Instant::now();
    servers.disconnect(&plain).await;
    println!("disconnect: {:?}", started.elapsed());
    assert!(ssh_memory().is_empty(), "no ssh left after disconnect");
    let started = Instant::now();
    let connection = servers.connect(&plain).await.unwrap();
    println!("connect to a running server: {:?}", started.elapsed());
    assert_eq!(ask(&connection).await, first);

    // A lost connection: the server side of the session is killed under the tunnel.
    let mut state = connection.state();
    let local = connection.local_port();
    let started = Instant::now();
    wsl(&["sh", "-c", "pkill -KILL -U 4321 sshd"]);
    until(&mut state, false).await;
    until(&mut state, true).await;
    println!(
        "reconnected after a dropped session: {:?}",
        started.elapsed()
    );
    assert_eq!(connection.local_port(), local);
    assert_eq!(ask(&connection).await, first);

    // The server dies and leaves its socket file: asking again starts a new one.
    sshd.sh("kill -KILL $(cat .vanish/ssh/pid)");
    let connection = servers.connect(&plain).await.unwrap();
    let second = ask(&connection).await;
    assert_ne!(second["pid"], first["pid"]);
    servers.disconnect(&plain).await;

    // An update replaces the server; an older app does not put it back.
    let (newer, _prompts) = client.servers("1.2.0");
    let connection = newer.connect(&plain).await.unwrap();
    let updated = ask(&connection).await;
    assert_eq!(updated["version"], "1.2.0");
    assert_eq!(sshd.sh(installed), "1.1.0\n1.2.0");
    newer.disconnect(&plain).await;
    let connection = servers.connect(&plain).await.unwrap();
    assert_eq!(ask(&connection).await, updated);

    // Stop, then adopt a server somebody else runs there.
    assert_eq!(servers.stop(&plain).await, Ok(Stopped::Stopped));
    assert_eq!(
        sshd.sh("pgrep -U 4321 -f vanish-server || echo none"),
        "none"
    );
    assert_eq!(
        sshd.sh("test -e .vanish/ssh/server.sock || echo gone"),
        "gone"
    );
    assert_eq!(servers.stop(&plain).await, Ok(Stopped::NotRunning));
    sshd.sh(
        "setpriv --reuid=4321 --regid=4321 --clear-groups setsid nohup .vanish/server/versions/1.2.0/vanish-server \
         serve --host 127.0.0.1 --port 4555 --base-dir \"$PWD/.vanish\" >/dev/null 2>&1 </dev/null & sleep 1",
    );
    let connection = servers.connect(&plain).await.unwrap();
    assert!(matches!(
        &*connection.state().borrow(),
        TunnelState::Connected(server)
            if !server.managed() && server.endpoint == Endpoint::Port(4555)
    ));
    assert_eq!(servers.stop(&plain).await, Ok(Stopped::External));
    assert_eq!(servers.remove(&plain).await, Ok(Stopped::External));
    assert_eq!(sshd.sh("ls .vanish"), "userdata");
    sshd.sh("pkill -TERM -U 4321 -f vanish-server; sleep 0.5");

    // An SSH server that does not forward to sockets says so; no port is used instead.
    let (servers, _prompts) = client.servers("1.2.0");
    let other = target("other");
    let started = Instant::now();
    let error = servers.connect(&other).await.unwrap_err();
    println!("refused after {:?}: {error}", started.elapsed());
    assert!(matches!(error, SshError::ForwardingRefused(_)), "{error:?}");
    assert_eq!(servers.remove(&other).await, Ok(Stopped::Stopped));

    // Passphrase and password, asked through the helper.
    for (alias, secret) in [("locked", PASSPHRASE), ("typed", PASSWORD)] {
        let (servers, mut prompts) = client.servers("1.2.0");
        let wanted = target(alias);
        let mut connect = std::pin::pin!(servers.connect(&wanted));
        let mut asked = Vec::new();
        let connection = loop {
            tokio::select! {
                done = &mut connect => break done.unwrap(),
                Some(prompt) = prompts.recv() => {
                    println!("asked: {}", prompt.prompt.trim());
                    asked.push(prompt.attempt);
                    let answer = if asked.len() == 1 { "not it" } else { secret };
                    prompt.answer(answer.to_owned());
                }
            }
        };
        assert_eq!(asked, [1, 2], "{alias}: one wrong answer, then remembered");
        assert_eq!(ask(&connection).await["version"], "1.2.0");
        servers.disconnect(&wanted).await;

        let mut connect = std::pin::pin!(servers.connect(&wanted));
        let error = loop {
            tokio::select! {
                done = &mut connect => break done.unwrap_err(),
                Some(prompt) = prompts.recv() => drop(prompt),
            }
        };
        assert_eq!(error, SshError::AuthCancelled(alias.to_owned()));
    }

    // Stop and remove.
    let (servers, _prompts) = client.servers("1.2.0");
    servers.connect(&plain).await.unwrap();
    assert_eq!(servers.remove(&plain).await, Ok(Stopped::Stopped));
    assert_eq!(sshd.sh("ls .vanish"), "userdata");
    assert_eq!(
        sshd.sh("pgrep -U 4321 -f vanish-server || echo none"),
        "none"
    );
    assert!(ssh_memory().is_empty());
}
