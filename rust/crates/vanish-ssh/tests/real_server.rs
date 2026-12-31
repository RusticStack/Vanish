//! The system's `ssh`, an OpenSSH server run by the same user with keys made for the run, and the
//! real server program. Everything is in a temporary folder, which is also the home on the far side.
//!
//! `VANISH_SERVER_BIN=…/vanish cargo test -p vanish-ssh --test real_server -- --ignored --nocapture`

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use vanish_ssh::{
    ClaudeFiles, Connection, ServerBinaries, ServerInstall, SshOptions, SshServers, SshTarget,
    Stopped, TunnelState,
};

struct Sshd {
    child: Child,
    stop: Command,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // The server lives past sshd. Ask it to exit before its socket disappears.
            let _ = self.stop.status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn key(file: &Path) -> String {
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "throwaway", "-f"])
        .arg(file)
        .status();
    assert!(made.unwrap().success());
    std::fs::read_to_string(file.with_extension("pub")).unwrap()
}

fn start_sshd(folder: &Path, home: &Path, program: &Path) -> Sshd {
    let free = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let at = folder.display();
    let host_key = key(&folder.join("host"));
    let user_key = key(&folder.join("user"));
    std::fs::write(folder.join("authorized_keys"), user_key).unwrap();
    let config = format!(
        "Port {port}\nListenAddress 127.0.0.1\nHostKey {at}/host\nAuthorizedKeysFile {at}/authorized_keys\n\
         PidFile none\nStrictModes no\nUsePAM no\nPasswordAuthentication no\n\
         SetEnv HOME={} SHELL=/bin/bash VANISH_REPLAY=1\n",
        home.display()
    );
    std::fs::write(folder.join("sshd_config"), config).unwrap();
    let known = format!("[127.0.0.1]:{port} {host_key}");
    std::fs::write(folder.join("known_hosts"), known).unwrap();
    let config = format!(
        "Host far\n  HostName 127.0.0.1\n  Port {port}\n  IdentityFile {at}/user\n  IdentitiesOnly yes\n  \
         IdentityAgent none\n  UserKnownHostsFile {at}/known_hosts\n  GlobalKnownHostsFile none\n  \
         StrictHostKeyChecking yes\n"
    );
    std::fs::write(folder.join("config"), config).unwrap();
    let sshd = Command::new("/usr/sbin/sshd")
        .args(["-D", "-e", "-f"])
        .arg(folder.join("sshd_config"))
        .stdin(Stdio::null())
        .stderr(std::fs::File::create(folder.join("sshd.log")).unwrap())
        .spawn();
    let mut stop = Command::new(program);
    stop.arg("end-when-idle")
        .arg(home.join(".vanish/ssh/server.sock"));
    let sshd = Sshd {
        child: sshd.unwrap(),
        stop,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        let log = std::fs::read_to_string(folder.join("sshd.log")).unwrap();
        assert!(Instant::now() < deadline, "sshd does not listen: {log}");
        std::thread::sleep(Duration::from_millis(50));
    }
    sshd
}

async fn environment(connection: &Connection) -> serde_json::Value {
    let port = connection.local_port();
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await;
    let mut stream = stream.unwrap();
    let request = format!(
        "GET /.well-known/vanish/environment HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
         x-vanish-app: test\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    let body = answer.split_once("\r\n\r\n").expect(&answer).1;
    serde_json::from_str(body).expect(&answer)
}

/// The processes whose command line names the folder.
fn left_in(folder: &Path) -> Vec<String> {
    let folder = folder.display().to_string();
    let commands = std::fs::read_dir("/proc").unwrap().filter_map(|entry| {
        let command = std::fs::read(entry.ok()?.path().join("cmdline")).ok()?;
        Some(String::from_utf8_lossy(&command).replace('\0', " "))
    });
    commands
        .filter(|command| command.contains(&folder) && !command.contains("sshd"))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs sshd and VANISH_SERVER_BIN"]
async fn the_real_server_is_installed_used_and_stopped_over_ssh() {
    let program = PathBuf::from(std::env::var_os("VANISH_SERVER_BIN").unwrap());
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().join("home");
    std::fs::create_dir(&home).unwrap();
    // As nvm and others are set up: after the line that ends the file for other shells.
    let profile = r#"echo Welcome
case $- in *i*) ;; *) return ;; esac
export PATH="$HOME/tools:$PATH"
export VANISH_ENVIRONMENT_LABEL="${PATH%%:*}"
"#;
    std::fs::write(home.join(".bashrc"), profile).unwrap();
    std::fs::write(home.join(".bash_profile"), ". ~/.bashrc\n").unwrap();
    let _sshd = start_sshd(folder.path(), &home, &program);

    let app = |version: &str, program: &Path| {
        let options = SshOptions {
            config_file: Some(folder.path().join("config")),
            ..SshOptions::default()
        };
        let install = ServerInstall {
            binaries: ServerBinaries {
                version: version.to_owned(),
                linux_x64: Some(program.to_owned()),
                linux_arm64: Some(program.to_owned()),
            },
            launcher_id: Some("00112233445566778899aabbccddeeff".to_owned()),
        };
        SshServers::new(options, install).unwrap()
    };
    let version = env!("CARGO_PKG_VERSION");
    let mut next = semver::Version::parse(version).unwrap();
    next.patch += 1;
    let busy_version = next.to_string();
    next.patch += 1;
    let final_version = next.to_string();
    let servers = app(version, &program);
    let far = SshTarget::parse("far", "", "").unwrap();
    let log = || std::fs::read_to_string(folder.path().join("sshd.log")).unwrap();
    let started = Instant::now();
    let connection = match servers.connect(&far).await {
        Ok(connection) => connection,
        Err(error) => panic!("{error:?}\n{}", log()),
    };
    println!("installed and started after {:?}", started.elapsed());
    let first = environment(&connection).await;
    assert_eq!(first["serverVersion"], version, "{first}");
    // Let the test profile report the first entry through the server's own descriptor.
    assert_eq!(first["label"], home.join("tools").to_str().unwrap());

    let state = home.join(".vanish/ssh");
    let pid = std::fs::read_to_string(state.join("pid")).unwrap();

    // Claude's Node.js and worker, when they lie beside the server program.
    let with_claude = program.with_file_name("claude.tar.zst").is_file();
    if with_claude {
        let started = Instant::now();
        let files = servers.ensure_claude(&far, || println!("sending")).await;
        assert_eq!(files.unwrap(), ClaudeFiles::Sent);
        println!("what Claude needs is there after {:?}", started.elapsed());
        let files = servers.ensure_claude(&far, || panic!("sent twice")).await;
        assert_eq!(files.unwrap(), ClaudeFiles::Present);
        let claude = home
            .join(".vanish/server/versions")
            .join(version)
            .join("claude");
        let worker = Command::new(claude.join("node"))
            .arg(claude.join("worker.mjs"))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&worker.stderr).into_owned();
        assert!(worker.status.success(), "{said}");
    }

    // It goes on without the connection and is found again.
    servers.disconnect(&far).await;
    let started = Instant::now();
    let connection = servers.connect(&far).await.unwrap();
    println!("found again after {:?}", started.elapsed());
    assert_eq!(
        environment(&connection).await["environmentId"],
        first["environmentId"]
    );
    assert_eq!(std::fs::read_to_string(state.join("pid")).unwrap(), pid);

    // The next version of the app puts its server there. While an agent works the old one stays.
    servers.disconnect(&far).await;
    let busy = folder.path().join("busy");
    let script = format!(
        "#!/bin/bash\n[ \"$1\" = end-when-idle ] && exit 0\nexec -a \"$0\" '{}' \"$@\"\n",
        program.display()
    );
    std::fs::write(&busy, script).unwrap();
    let servers = app(&busy_version, &busy);
    let connection = servers.connect(&far).await.unwrap();
    let used = connection.state().borrow().clone();
    assert!(
        matches!(&used, TunnelState::Connected(server) if server.version.as_deref() == Some(version)),
        "{used:?}"
    );
    assert_eq!(std::fs::read_to_string(state.join("pid")).unwrap(), pid);
    let ended = Command::new("kill").arg(pid.trim()).status();
    assert!(ended.unwrap().success());
    let mut states = connection.state();
    let renewed = states.wait_for(|state| {
        matches!(state, TunnelState::Connected(server) if server.version.as_ref() == Some(&busy_version))
    });
    let asks = async {
        loop {
            // As the app does when its connection breaks.
            connection.check();
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    tokio::select! {
        renewed = tokio::time::timeout(Duration::from_secs(60), renewed) => drop(renewed.unwrap()),
        () = asks => {}
    }
    let busy_pid = std::fs::read_to_string(state.join("pid")).unwrap();
    servers.disconnect(&far).await;

    // Where no agent works the next one takes over at once and leaves nothing of the old one.
    let servers = app(&final_version, &program);
    let started = Instant::now();
    servers.connect(&far).await.unwrap();
    println!("replaced after {:?}", started.elapsed());
    assert_ne!(
        std::fs::read_to_string(state.join("pid")).unwrap(),
        busy_pid
    );
    let versions = std::fs::read_dir(home.join(".vanish/server/versions")).unwrap();
    let versions: Vec<_> = versions.map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(versions, [final_version.as_str()]);
    if with_claude {
        let files = servers.ensure_claude(&far, || panic!("sent again")).await;
        assert_eq!(files.unwrap(), ClaudeFiles::Present);
    }

    let started = Instant::now();
    assert_eq!(servers.stop(&far).await.unwrap(), Stopped::Stopped);
    println!("stopped after {:?}", started.elapsed());
    assert!(!state.join("server.sock").exists());
    servers.close_all().await;
    assert_eq!(left_in(folder.path()), Vec::<String>::new());
    assert_eq!(servers.remove(&far).await.unwrap(), Stopped::NotRunning);
    assert!(!state.exists() && !home.join(".vanish/server").exists());
}
