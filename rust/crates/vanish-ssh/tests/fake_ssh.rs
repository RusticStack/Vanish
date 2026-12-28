//! The crate against a fake `ssh`. This program is that fake (when its arguments are `ssh`'s), its
//! own askpass helper, and the tests. The fake takes its script from files beside the `-F` config:
//! what each remote step prints, how to fail, and which password it wants.

// Helpers of an integration test are not `#[test]` functions, which clippy.toml exempts.
#![allow(clippy::unwrap_used)]

use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, watch};
use vanish_ssh::{
    Askpass, ClaudeFiles, Connection, Endpoint, PasswordPrompt, ServerBinaries, ServerInstall,
    SshError, SshOptions, SshServers, SshTarget, Stopped, Timeouts, TunnelState,
};

const LAUNCHER: &str = "0123456789abcdef0123456789abcdef";
const SOCKET: &str = "/home/julius/.vanish/ssh/server.sock";

fn main() -> ExitCode {
    // The fake is looked for first: `ssh` itself gets the askpass variable too.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "-F" || arg == "-V") {
        return fake(&args);
    }
    if let [command, cache, version, platform] = args.as_slice()
        && command == "deployment"
    {
        let cache = Path::new(cache);
        append(cache.join("downloads"), &format!("{version} {platform}"));
        if cache.join("offline").exists() {
            return fail("offline");
        }
        let folder = cache
            .join(version)
            .join(platform)
            .join("Vanish/server")
            .join(platform);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("vanish"), format!("{platform} server")).unwrap();
        std::fs::write(folder.join("claude.tar.zst"), format!("{platform} worker")).unwrap();
        return ExitCode::SUCCESS;
    }
    if let Some(code) = vanish_ssh::askpass::run_if_requested() {
        return code;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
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
                runtime.block_on($name());
                println!("test {} ... ok ({:?})", stringify!($name), started.elapsed());
            })*
        }};
    }
    tests!(
        installs_starts_and_tunnels_with_one_process,
        checks_bundled_files_only_when_the_host_needs_them,
        compact_deployments_are_pinned_cached_and_reusable_offline,
        updates_only_what_is_older_and_ours,
        reconnects_on_the_same_port,
        gives_clear_reasons,
        asks_for_the_password_once_and_again_when_wrong,
        stops_removes_and_disconnects,
        replaces_a_forward_that_stopped_answering,
        gives_up_on_an_answer_that_never_comes,
        reaches_the_socket_of_any_home,
        says_when_the_ssh_server_will_not_forward,
        asks_for_every_one_time_code,
        sends_what_claude_needs_once_and_only_when_asked,
    );
    ExitCode::SUCCESS
}

// ---- the fake ----

fn read(path: PathBuf) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn digest(bytes: impl AsRef<[u8]>) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn append(path: PathBuf, line: &str) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(file, "{line}").unwrap();
}

fn fail(message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::from(255)
}

/// Asks through `SSH_ASKPASS` as `ssh` does; `None` when the helper refuses.
fn askpass(prompt: &str) -> Option<String> {
    let program = std::env::var("SSH_ASKPASS").ok()?;
    let output = Command::new(program.trim_matches('"'))
        .arg(prompt)
        .output()
        .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned()
    })
}

fn fake(args: &[String]) -> ExitCode {
    if args[0] == "-V" {
        eprintln!("OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2");
        return ExitCode::SUCCESS;
    }
    let dir = Path::new(&args[1]).parent().unwrap().to_path_buf();
    let end = args.iter().position(|arg| arg == "--").unwrap();
    let (options, remote) = (&args[..end], &args[end + 2..]);
    append(dir.join("calls"), &args.join(" "));
    if options.iter().any(|arg| arg == "-G") {
        println!("user julius\nhostname devbox.internal\nport 2222");
        return ExitCode::SUCCESS;
    }
    if let Some(message) = read(dir.join("fail")) {
        return fail(message.trim_end());
    }
    if dir.join("hang").exists() {
        std::thread::sleep(Duration::from_secs(20));
    }
    if let Some(question) = read(dir.join("question")) {
        let answer = askpass(&question);
        append(dir.join("answers"), answer.as_deref().unwrap_or("<none>"));
        if answer.is_none() {
            return fail("Host key verification failed.");
        }
    }
    if dir.join("code").exists() && askpass("(julius@devbox) Verification code: ").is_none() {
        return fail("julius@devbox: Permission denied (keyboard-interactive).");
    }
    if let Some(password) = read(dir.join("password")) {
        let batch = options.iter().any(|arg| arg == "BatchMode=yes");
        let right = !batch
            && (0..3)
                .map_while(|_| askpass("julius@devbox's password: "))
                .any(|answer| answer == password);
        if !right {
            return fail("julius@devbox: Permission denied (publickey,password).");
        }
    }

    if let Some(at) = options.iter().position(|arg| arg == "-L") {
        return tunnel(&dir, &options[at + 1]);
    }
    if remote
        .get(2)
        .is_some_and(|script| script.contains("sha256sum"))
    {
        let mut program = Vec::new();
        std::io::stdin().read_to_end(&mut program).unwrap();
        let sha = digest(&program);
        if remote.last() != Some(&sha) {
            eprintln!("The uploaded server does not match its checksum.");
            return ExitCode::from(1);
        }
        append(dir.join("uploads"), &format!("{} {sha}", program.len()));
        return ExitCode::SUCCESS;
    }
    if remote
        .get(2)
        .is_some_and(|script| script.contains("install-claude"))
    {
        let sent = std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
        append(
            dir.join("claude"),
            &format!("{sent} {}", remote[4..].join(" ")),
        );
        return ExitCode::SUCCESS;
    }
    let mut script = String::new();
    std::io::stdin().read_to_string(&mut script).unwrap();
    let (step, otherwise) = if script.contains("say os") {
        // A file `probe` can report another path: the last one counts.
        println!("@vanish socket={SOCKET}");
        ("probe", "@vanish os=Linux\n@vanish arch=x86_64")
    } else if script.contains("report()") {
        append(dir.join("starts"), remote.last().unwrap());
        (
            "start",
            "welcome to devbox\n@vanish kind=managed\n@vanish version=1.2.0",
        )
    } else if script.contains("say stopped") {
        ("stop", "@vanish stopped=yes")
    } else {
        ("log", "a line of the server log")
    };
    append(dir.join("steps"), step);
    println!(
        "{}",
        read(dir.join(step)).unwrap_or_else(|| otherwise.to_owned())
    );
    ExitCode::SUCCESS
}

/// Listens on the local end of `-L` and answers like a server, until stdin closes or the file
/// `drop` appears.
fn tunnel(dir: &Path, forward: &str) -> ExitCode {
    let port: u16 = forward.split(':').nth(1).unwrap().parse().unwrap();
    let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else {
        return fail("Could not request local forwarding.");
    };
    println!("@vanish-tunnel");
    std::io::stdout().flush().unwrap();
    let dir = dir.to_path_buf();
    let serving = dir.clone();
    std::thread::spawn(move || {
        let mut held: Vec<TcpStream> = Vec::new();
        for stream in listener.incoming().flatten() {
            let mut reader = std::io::BufReader::new(&stream);
            let mut head = String::new();
            while reader.read_line(&mut head).is_ok_and(|read| read > 2) {}
            append(
                serving.join("requests"),
                head.lines().next().unwrap_or_default(),
            );
            if serving.join("refused").exists() {
                eprintln!("channel 2: open failed: connect failed: open failed");
            } else if serving.join("silent").exists() {
                held.push(stream);
            } else if !serving.join("closed").exists() {
                let _ = (&stream).write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
            }
        }
    });
    let (closed, input) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let _ = closed.send(());
    });
    loop {
        if input.recv_timeout(Duration::from_millis(20)).is_ok() {
            append(dir.join("closed-by-app"), "yes");
            return ExitCode::SUCCESS;
        }
        if std::fs::remove_file(dir.join("drop")).is_ok() {
            return fail("client_loop: send disconnect: Connection reset");
        }
    }
}

// ---- the tests ----

struct Setup {
    dir: tempfile::TempDir,
    servers: SshServers,
    prompts: mpsc::Receiver<PasswordPrompt>,
    target: SshTarget,
}

impl Setup {
    fn new(change: impl FnOnce(&mut SshOptions, &mut ServerInstall)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("server-x64");
        std::fs::write(&program, vec![7_u8; 3_000_000]).unwrap();
        let (sender, prompts) = mpsc::channel(4);
        let me = std::env::current_exe().unwrap();
        let mut options = SshOptions {
            deployment: None,
            program: me.clone(),
            config_file: Some(dir.path().join("config")),
            askpass: Some(Askpass {
                program: me,
                prompts: sender,
            }),
            timeouts: Timeouts {
                ready: Duration::from_secs(3),
                probe: Duration::from_millis(500),
                ..Timeouts::default()
            },
        };
        let mut install = ServerInstall {
            binaries: ServerBinaries {
                version: "1.2.0".to_owned(),
                linux_x64: Some(program),
                linux_arm64: None,
            },
            launcher_id: Some(LAUNCHER.to_owned()),
        };
        change(&mut options, &mut install);
        Self {
            servers: SshServers::new(options, install).unwrap(),
            dir,
            prompts,
            target: SshTarget::parse("devbox", "", "").unwrap(),
        }
    }

    fn put(&self, name: &str, content: &str) {
        std::fs::write(self.dir.path().join(name), content).unwrap();
    }

    fn remove(&self, name: &str) {
        std::fs::remove_file(self.dir.path().join(name)).unwrap();
    }

    fn lines(&self, name: &str) -> Vec<String> {
        read(self.dir.path().join(name))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Answers every question with the next of `answers`; `None` cancels. Returns what was asked.
    async fn answering<T>(
        &mut self,
        answers: &[Option<&str>],
        work: impl Future<Output = T>,
    ) -> (T, Vec<(String, u32)>) {
        let mut asked = Vec::new();
        let mut answers = answers.iter();
        let mut work = std::pin::pin!(work);
        loop {
            tokio::select! {
                done = &mut work => return (done, asked),
                Some(prompt) = self.prompts.recv() => {
                    asked.push((prompt.prompt.clone(), prompt.attempt));
                    match answers.next().copied().flatten() {
                        Some(answer) => prompt.answer(answer.to_owned()),
                        None => drop(prompt),
                    }
                }
            }
        }
    }
}

async fn until(
    state: &mut watch::Receiver<TunnelState>,
    wanted: impl Fn(&TunnelState) -> bool,
) -> TunnelState {
    let found = tokio::time::timeout(Duration::from_secs(20), state.wait_for(wanted));
    found.await.unwrap().unwrap().clone()
}

async fn answers(connection: &Connection) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let address = ("127.0.0.1", connection.local_port());
    let Ok(mut stream) = tokio::net::TcpStream::connect(address).await else {
        return false;
    };
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .unwrap();
    let mut start = [0; 4];
    stream.read_exact(&mut start).await.is_ok()
}

async fn installs_starts_and_tunnels_with_one_process() {
    let setup = Setup::new(|_, _| {});
    let connection = setup.servers.connect(&setup.target).await.unwrap();
    assert!(answers(&connection).await);
    assert!(matches!(
        &*connection.state().borrow(),
        TunnelState::Connected(server)
            if server.managed() && server.endpoint == Endpoint::Socket(SOCKET.to_owned())
    ));
    assert_eq!(setup.lines("uploads").len(), 1);
    assert!(setup.lines("uploads")[0].starts_with("3000000 "));
    assert_eq!(setup.lines("steps"), ["probe", "start"]);
    let calls = setup.lines("calls");
    let tunnel = calls.last().unwrap();
    let forward = format!("-L 127.0.0.1:{}:{SOCKET} ", connection.local_port());
    assert!(tunnel.contains(&forward), "{tunnel}");
    assert!(tunnel.contains("ExitOnForwardFailure=yes"));
    assert!(tunnel.contains("RemoteCommand=none"));
    assert!(tunnel.contains("-- devbox sh -c"));
    assert_eq!(
        setup.lines("requests")[0],
        "GET /.well-known/vanish/environment HTTP/1.1"
    );

    // A second use of the same server is the same tunnel.
    let again = setup.servers.connect(&setup.target).await.unwrap();
    assert_eq!(again.local_port(), connection.local_port());
    assert_eq!(setup.lines("calls").len(), calls.len());

    setup.servers.close_all().await;
    assert_eq!(setup.lines("closed-by-app"), ["yes"]);
    assert_eq!(*connection.state().borrow(), TunnelState::Closed);
    assert!(!answers(&connection).await);

    let resolved = setup.servers.resolve("devbox").await;
    assert_eq!(resolved.to_string(), "julius@devbox.internal:2222");
}

async fn checks_bundled_files_only_when_the_host_needs_them() {
    let server = digest("linux-x64 server");
    let worker = digest("linux-x64 worker");
    let probe = "@vanish os=Linux\n@vanish arch=x86_64";
    let running = format!("{probe}\n@vanish running=77\n@vanish version=1.2.0\n@vanish glibc=yes");
    for compact in [false, true] {
        let index = if compact { "deployment" } else { "checksums" };
        let setup = Setup::new(|options, _| {
            let folder = options.config_file.as_ref().unwrap().parent().unwrap();
            options.deployment = Some(if compact {
                vanish_ssh::Deployment::new(
                    folder.join(index),
                    options.program.clone(),
                    folder.to_owned(),
                )
            } else {
                vanish_ssh::Deployment::offline(folder.join(index))
            });
        });
        setup.put(index, &format!("1.2.0 linux-x64 {server} {worker}"));
        setup.put("server-x64", "damaged program");
        setup.put("claude.tar.zst", "damaged worker");
        setup.put("probe", &format!("{probe}\n@vanish installed={server}"));
        let connection = setup.servers.connect(&setup.target).await.unwrap();
        setup.put("probe", &format!("{running}\n@vanish claude={worker}"));
        let ensure = || setup.servers.ensure_claude(&setup.target, || {});
        assert_eq!(ensure().await.unwrap(), ClaudeFiles::Present);

        setup.put("probe", &running);
        let prepare = || setup.servers.prepare_update(&setup.target);
        assert!(matches!(
            prepare().await,
            Err(SshError::MissingServerBinary(_))
        ));
        assert!(matches!(
            ensure().await,
            Err(SshError::MissingServerBinary(_))
        ));
        if !compact {
            setup.remove("claude.tar.zst");
            assert!(matches!(
                ensure().await,
                Err(SshError::MissingServerBinary(_))
            ));
        }
        assert!(setup.lines("uploads").is_empty());
        assert!(setup.lines("claude").is_empty());
        assert!(answers(&connection).await);

        setup.put("server-x64", "linux-x64 server");
        setup.put("claude.tar.zst", "linux-x64 worker");
        prepare().await.unwrap();
        assert_eq!(ensure().await.unwrap(), ClaudeFiles::Sent);
        assert_eq!(setup.lines("uploads"), [format!("16 {server}")]);
        assert_eq!(setup.lines("claude"), [format!("16 1.2.0 {worker}")]);
        assert!(setup.lines("downloads").is_empty());
        setup.servers.close_all().await;
    }
}

async fn compact_deployments_are_pinned_cached_and_reusable_offline() {
    for (platform, arch) in [("linux-x64", "x86_64"), ("linux-arm64", "aarch64")] {
        let server = digest(format!("{platform} server"));
        let worker = digest(format!("{platform} worker"));
        let pins = format!("1.2.0 {platform} {server} {worker}");
        let setup = Setup::new(|options, install| {
            let folder = options.config_file.as_ref().unwrap().parent().unwrap();
            let cache = folder.join("my cache");
            std::fs::create_dir(&cache).unwrap();
            options.deployment = Some(vanish_ssh::Deployment::new(
                folder.join("deployment"),
                options.program.clone(),
                cache,
            ));
            install.binaries.linux_x64 = None;
        });
        setup.put("deployment", &pins);
        let probe = format!("@vanish os=Linux\n@vanish arch={arch}");
        setup.put("probe", &probe);
        let downloads = || setup.lines("my cache/downloads");
        setup.servers.test(&setup.target).await.unwrap();
        assert!(downloads().is_empty());
        setup.put("probe", &format!("{probe}\n@vanish installed={server}"));
        setup.servers.connect(&setup.target).await.unwrap();
        setup.servers.disconnect(&setup.target).await;
        assert!(downloads().is_empty());
        assert!(setup.lines("uploads").is_empty());

        setup.put("probe", &probe);
        let cold = Instant::now();
        setup.servers.connect(&setup.target).await.unwrap();
        let first = cold.elapsed();
        assert_eq!(downloads(), [format!("1.2.0 {platform}")]);
        assert!(setup.lines("uploads")[0].ends_with(&server));
        assert!(setup.lines("claude").is_empty());
        setup.put("my cache/offline", "");
        setup.put(
            "probe",
            &format!("{probe}\n@vanish running=77\n@vanish version=1.2.0\n@vanish glibc=yes"),
        );
        let sent = setup
            .servers
            .ensure_claude(&setup.target, || {})
            .await
            .unwrap();
        assert_eq!(sent, ClaudeFiles::Sent);
        assert!(setup.lines("claude")[0].ends_with(&worker));
        setup.servers.disconnect(&setup.target).await;

        setup.put("probe", &probe);
        let offline = Instant::now();
        let connected = setup.servers.connect(&setup.target).await.unwrap();
        println!(
            "Fake SSH on {platform}, first install {first:?}, offline reinstall {:?}",
            offline.elapsed()
        );
        assert_eq!(downloads().len(), 1);
        assert_eq!(setup.lines("uploads").len(), 2);
        setup.put(
            &format!("my cache/1.2.0/{platform}/Vanish/server/{platform}/vanish"),
            "corrupt",
        );
        setup.put(
            "probe",
            &format!("{probe}\n@vanish running=77\n@vanish version=1.0.0"),
        );
        let error = setup
            .servers
            .prepare_update(&setup.target)
            .await
            .unwrap_err();
        assert!(matches!(error, SshError::MissingServerBinary(_)), "{error}");
        assert!(answers(&connected).await);
        assert_eq!(downloads().len(), 2);
        assert_eq!(setup.lines("uploads").len(), 2);
        assert!(!setup.lines("steps").iter().any(|step| step == "stop"));
        setup.servers.disconnect(&setup.target).await;
        setup.put("probe", &probe);
        setup.put("deployment", &pins.replace("1.2.0", "1.1.0"));
        assert!(setup.servers.connect(&setup.target).await.is_err());
        assert_eq!(downloads().len(), 2);
    }
}

async fn updates_only_what_is_older_and_ours() {
    let running = |version: &str, launcher: &str| {
        format!(
            "@vanish os=Linux\n@vanish arch=x86_64\n@vanish running=77\n\
             @vanish version={version}\n@vanish sha=abc\n@vanish launcher={launcher}"
        )
    };
    let other = "f".repeat(32);
    // (what runs, the pid that gets replaced, whether the program is sent)
    for (probe, replaced, sent) in [
        (running("1.1.9", LAUNCHER), "77", true),
        (running("1.2.0-rc.1", LAUNCHER), "77", true),
        // The same version built differently.
        (running("1.2.0", LAUNCHER), "77", true),
        (running("1.3.0", LAUNCHER), "-", false),
        (running("1.1.9", &other), "-", false),
        (
            "@vanish os=Linux\n@vanish arch=x86_64\n@vanish external=4000".to_owned(),
            "-",
            false,
        ),
    ] {
        let setup = Setup::new(|_, _| {});
        setup.put("probe", &probe);
        setup.servers.connect(&setup.target).await.unwrap();
        // The start script's arguments end: launcher, pid, ticks.
        let calls = setup.lines("calls");
        let start = calls
            .iter()
            .find(|call| call.contains("exec sh -s -- 1.2.0 "))
            .unwrap();
        assert!(
            start.contains(&format!(" {LAUNCHER} {replaced} 600")),
            "{probe}: {start}"
        );
        assert_eq!(!setup.lines("uploads").is_empty(), sent, "{probe}");
        setup.servers.close_all().await;
    }

    // A program that is already there is not sent again.
    let setup = Setup::new(|_, _| {});
    let sha = digest(vec![7_u8; 3_000_000]);
    setup.put(
        "probe",
        &format!(
            "@vanish os=Linux\n@vanish arch=x86_64\n@vanish there=1.2.0\n@vanish installed={sha}"
        ),
    );
    let found = setup.servers.test(&setup.target).await.unwrap();
    assert_eq!(
        (found.server, found.installed.as_deref()),
        (None, Some("1.2.0"))
    );
    setup.servers.connect(&setup.target).await.unwrap();
    assert!(setup.lines("uploads").is_empty());
    setup.servers.close_all().await;

    // A server somebody else runs there is reached on its port.
    let setup = Setup::new(|_, _| {});
    setup.put(
        "probe",
        "@vanish os=Linux\n@vanish arch=x86_64\n@vanish external=4000",
    );
    setup.put("start", "@vanish kind=external\n@vanish port=4000");
    let connection = setup.servers.connect(&setup.target).await.unwrap();
    assert!(matches!(
        &*connection.state().borrow(),
        TunnelState::Connected(server)
            if !server.managed() && server.endpoint == Endpoint::Port(4000)
    ));
    let forward = format!("-L 127.0.0.1:{}:127.0.0.1:4000 ", connection.local_port());
    assert!(setup.lines("calls").pop().unwrap().contains(&forward));
    setup.servers.close_all().await;
}

async fn reconnects_on_the_same_port() {
    let setup = Setup::new(|_, _| {});
    let connection = setup.servers.connect(&setup.target).await.unwrap();
    let port = connection.local_port();
    let mut state = connection.state();
    setup.put(
        "fail",
        "ssh: connect to host devbox port 22: Connection refused",
    );
    setup.put("drop", "");
    let lost = until(
        &mut state,
        |state| matches!(state, TunnelState::Reconnecting { attempt, .. } if *attempt >= 2),
    )
    .await;
    assert!(
        matches!(
            &lost,
            TunnelState::Reconnecting {
                error: SshError::Unreachable(_),
                ..
            }
        ),
        "{lost:?}"
    );
    setup.remove("fail");
    connection.check();
    until(&mut state, |state| {
        matches!(state, TunnelState::Connected(_))
    })
    .await;
    assert_eq!(connection.local_port(), port);
    assert!(answers(&connection).await);

    // A cause that waiting cannot fix ends the retries.
    setup.put("fail", "Host key verification failed.");
    setup.put("drop", "");
    let gone = until(&mut state, |state| matches!(state, TunnelState::Failed(_))).await;
    assert!(matches!(
        gone,
        TunnelState::Failed(SshError::HostKeyUnknown(_))
    ));
    setup.remove("fail");
    let again = setup.servers.connect(&setup.target).await.unwrap();
    assert_eq!(again.local_port(), port);
    setup.servers.close_all().await;
}

type IsReason = fn(&SshError) -> bool;

async fn gives_clear_reasons() {
    let setup = Setup::new(|_, _| {});
    let cases: [(&str, IsReason); 7] = [
        (
            "Host key verification failed.",
            |e| matches!(e, SshError::HostKeyUnknown(text) if text.contains("Run `ssh devbox` in a terminal")),
        ),
        (
            "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nHost key verification failed.",
            |e| matches!(e, SshError::HostKeyChanged(_)),
        ),
        ("julius@devbox: Permission denied (publickey).", |e| {
            matches!(e, SshError::AuthFailed(_))
        }),
        (
            "ssh: Could not resolve hostname devbox: Name or service not known",
            |e| matches!(e, SshError::UnknownHost(_)),
        ),
        (
            "ssh: connect to host devbox port 22: Connection timed out",
            |e| matches!(e, SshError::Unreachable(_)),
        ),
        ("config: line 3: Bad configuration option: foo", |e| {
            matches!(e, SshError::BadConfig(_))
        }),
        (
            "kex_exchange_identification: Connection closed by remote host",
            |e| matches!(e, SshError::Connection(_)),
        ),
    ];
    for (stderr, expected) in cases {
        setup.put("fail", stderr);
        let error = setup.servers.test(&setup.target).await.unwrap_err();
        assert!(expected(&error), "{stderr}: {error:?}");
    }
    setup.remove("fail");

    setup.put("probe", "@vanish os=Darwin\n@vanish arch=arm64");
    let error = setup.servers.test(&setup.target).await.unwrap_err();
    assert!(error.to_string().contains("Darwin arm64"), "{error}");
    setup.put("probe", "@vanish os=Linux\n@vanish arch=aarch64");
    let error = setup.servers.connect(&setup.target).await.unwrap_err();
    assert!(
        matches!(error, SshError::MissingServerBinary(_)),
        "{error:?}"
    );
    setup.put(
        "probe",
        "@vanish os=Linux\n@vanish arch=x86_64\n@vanish missing= flock",
    );
    let error = setup.servers.test(&setup.target).await.unwrap_err();
    assert!(error.to_string().contains("flock"), "{error}");

    let gone = Setup::new(|options, _| options.program = PathBuf::from("no-such-ssh"));
    let error = gone.servers.test(&gone.target).await.unwrap_err();
    assert_eq!(error, SshError::ClientMissing);

    let slow = Setup::new(|options, _| options.timeouts.command = Duration::from_millis(400));
    slow.put("hang", "");
    let started = Instant::now();
    let error = slow.servers.test(&slow.target).await.unwrap_err();
    assert_eq!(error.to_string(), "SSH command timed out after 400ms.");
    assert!(started.elapsed() < Duration::from_secs(8));
}

async fn asks_for_the_password_once_and_again_when_wrong() {
    let mut setup = Setup::new(|_, _| {});
    setup.put("password", "right secret");
    let servers = std::mem::replace(&mut setup.servers, Setup::new(|_, _| {}).servers);
    let target = setup.target.clone();

    // The password loop holds this future inline. Large deployment futures overflowed the
    // Windows main thread in debug builds.
    let connecting = servers.connect(&target);
    let bytes = std::mem::size_of_val(&connecting);
    assert!(bytes <= 4096, "SSH connect holds {bytes} bytes inline");

    // Probe, upload, start and tunnel are four sign-ins and one question.
    let (connection, asked) = setup.answering(&[Some("right secret")], connecting).await;
    let connection = connection.unwrap();
    assert_eq!(asked, [("julius@devbox's password: ".to_owned(), 1)]);

    // A reconnect uses the answer without asking.
    let mut state = connection.state();
    setup.put("drop", "");
    until(&mut state, |state| {
        matches!(state, TunnelState::Reconnecting { .. })
    })
    .await;
    let ((), asked) = setup
        .answering(&[], async {
            until(&mut state, |state| {
                matches!(state, TunnelState::Connected(_))
            })
            .await;
        })
        .await;
    assert!(asked.is_empty());

    // Disconnecting forgets it. A wrong answer is asked again.
    servers.disconnect(&target).await;
    let (connection, asked) = setup
        .answering(
            &[Some("wrong"), Some("right secret")],
            servers.connect(&target),
        )
        .await;
    connection.unwrap();
    assert_eq!(
        asked
            .iter()
            .map(|(_, attempt)| *attempt)
            .collect::<Vec<_>>(),
        [1, 2]
    );

    servers.disconnect(&target).await;
    let (error, asked) = setup.answering(&[None], servers.connect(&target)).await;
    assert_eq!(
        error.unwrap_err(),
        SshError::AuthCancelled("devbox".to_owned())
    );
    assert_eq!(asked.len(), 1);

    // A host key question never reaches the person.
    setup.remove("password");
    setup.put(
        "question",
        "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
    );
    let (error, asked) = setup.answering(&[], servers.test(&target)).await;
    assert!(
        matches!(error, Err(SshError::HostKeyUnknown(_))),
        "{error:?}"
    );
    assert!(asked.is_empty());
    assert_eq!(setup.lines("answers").last().unwrap(), "<none>");

    // Without a way to ask, ssh runs in batch mode.
    let quiet = Setup::new(|options, _| options.askpass = None);
    quiet.put("password", "right secret");
    let error = quiet.servers.test(&quiet.target).await.unwrap_err();
    assert!(matches!(error, SshError::AuthFailed(_)), "{error:?}");
    assert!(quiet.lines("calls")[0].contains("BatchMode=yes"));
}

async fn stops_removes_and_disconnects() {
    let setup = Setup::new(|_, _| {});
    let connection = setup.servers.connect(&setup.target).await.unwrap();
    setup.servers.disconnect(&setup.target).await;
    assert_eq!(*connection.state().borrow(), TunnelState::Closed);
    assert_eq!(setup.lines("steps"), ["probe", "start"]);

    let connection = setup.servers.connect(&setup.target).await.unwrap();
    assert_eq!(
        setup.servers.stop(&setup.target).await,
        Ok(Stopped::Stopped)
    );
    assert_eq!(*connection.state().borrow(), TunnelState::Closed);
    let stop = setup.lines("calls").pop().unwrap();
    assert!(stop.contains(&format!("-- {LAUNCHER} stop")), "{stop}");

    for (printed, outcome) in [
        ("@vanish stopped=none", Stopped::NotRunning),
        ("@vanish stopped=foreign", Stopped::StartedElsewhere),
        ("@vanish stopped=external", Stopped::External),
    ] {
        setup.put("stop", printed);
        assert_eq!(setup.servers.remove(&setup.target).await, Ok(outcome));
    }
    assert!(setup.lines("calls").pop().unwrap().contains(" remove"));
}

async fn replaces_a_forward_that_stopped_answering() {
    let setup = Setup::new(|_, _| {});
    let connection = setup.servers.connect(&setup.target).await.unwrap();
    let mut state = connection.state();

    // Silence alone is a slow server; after a sleep it is a dead link.
    setup.put("silent", "");
    connection.check();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(matches!(&*state.borrow(), TunnelState::Connected(_)));
    connection.resumed();
    until(&mut state, |state| {
        matches!(state, TunnelState::Reconnecting { .. })
    })
    .await;
    setup.remove("silent");
    connection.check();
    until(&mut state, |state| {
        matches!(state, TunnelState::Connected(_))
    })
    .await;

    // A forward that closes every request leads to nothing.
    setup.put("closed", "");
    connection.check();
    until(&mut state, |state| {
        matches!(state, TunnelState::Reconnecting { .. })
    })
    .await;
    setup.remove("closed");
    connection.check();
    until(&mut state, |state| {
        matches!(state, TunnelState::Connected(_))
    })
    .await;
    setup.servers.close_all().await;

    // The server never answers: the error says so and carries its log.
    let dead = Setup::new(|options, _| options.timeouts.ready = Duration::from_millis(500));
    dead.put("closed", "");
    let error = dead.servers.connect(&dead.target).await.unwrap_err();
    assert!(
        matches!(&error, SshError::Tunnel(text) if text.contains("a line of the server log")),
        "{error:?}"
    );
}

async fn gives_up_on_an_answer_that_never_comes() {
    let mut setup = Setup::new(|options, _| {
        // Waiting for the person does not count against the command, which is why the longer wait
        // for them can be the one that ends. Both leave a loaded machine time to start processes.
        options.timeouts.prompt = Duration::from_secs(4);
        options.timeouts.command = Duration::from_secs(3);
    });
    setup.put("password", "right secret");
    let servers = std::mem::replace(&mut setup.servers, Setup::new(|_, _| {}).servers);
    let target = setup.target.clone();
    let test = servers.test(&target);
    let mut test = std::pin::pin!(test);
    let mut held = None;
    let error = loop {
        tokio::select! {
            done = &mut test => break done.unwrap_err(),
            Some(prompt) = setup.prompts.recv() => held = Some(prompt),
        }
    };
    assert_eq!(error, SshError::AuthTimedOut("devbox".to_owned()));
    let mut held = held.unwrap();
    tokio::time::timeout(Duration::from_secs(1), held.abandoned())
        .await
        .unwrap();
}

async fn reaches_the_socket_of_any_home() {
    let at = |path: &str| {
        let setup = Setup::new(|_, _| {});
        let probe = format!("@vanish os=Linux\n@vanish arch=x86_64\n@vanish socket={path}");
        setup.put("probe", &probe);
        setup
    };
    let setup = at(r"/home/a b:c%d\e/server.sock");
    let connection = setup.servers.connect(&setup.target).await.unwrap();
    let call = setup.lines("calls").pop().unwrap();
    let forward = format!(
        r"-L 127.0.0.1:{}:/home/a b\:c%%d\\e/server.sock ",
        connection.local_port()
    );
    assert!(call.contains(&forward), "{call}");
    setup.servers.close_all().await;

    for (path, why) in [
        (format!("/{}", "h".repeat(107)), "at most 107"),
        ("/home/${USER}/server.sock".to_owned(), "as a variable"),
    ] {
        let setup = at(&path);
        for error in [
            setup.servers.test(&setup.target).await.unwrap_err(),
            setup.servers.connect(&setup.target).await.unwrap_err(),
        ] {
            assert!(error.is_permanent());
            assert!(error.to_string().contains(why), "{error}");
        }
        assert!(setup.lines("uploads").is_empty());
    }
}

async fn says_when_the_ssh_server_will_not_forward() {
    let setup = Setup::new(|_, _| {});
    setup.put("refused", "");
    // What the second look finds: the server is there, so it was the SSH server that refused.
    setup.put(
        "probe",
        "@vanish os=Linux\n@vanish arch=x86_64\n@vanish running=77\n@vanish version=1.2.0",
    );
    let error = setup.servers.connect(&setup.target).await.unwrap_err();
    assert!(
        matches!(&error, SshError::ForwardingRefused(text) if text.contains("AllowStreamLocalForwarding")),
        "{error:?}"
    );
    assert!(error.is_permanent());

    // A server that has died is not the SSH server's doing.
    let setup = Setup::new(|options, _| options.timeouts.ready = Duration::from_millis(500));
    setup.put("refused", "");
    let error = setup.servers.connect(&setup.target).await.unwrap_err();
    assert!(matches!(error, SshError::Tunnel(_)), "{error:?}");
}

async fn asks_for_every_one_time_code() {
    let mut setup = Setup::new(|_, _| {});
    setup.put("code", "");
    let servers = std::mem::replace(&mut setup.servers, Setup::new(|_, _| {}).servers);
    let target = setup.target.clone();
    let code = [Some("123456"); 8];

    // Probe, upload, start and tunnel each sign in, and each asks.
    let (connection, asked) = setup.answering(&code, servers.connect(&target)).await;
    connection.unwrap();
    assert_eq!(asked.len(), 4);
    assert!(asked.iter().all(|(_, attempt)| *attempt == 1), "{asked:?}");
    servers.close_all().await;
}

async fn sends_what_claude_needs_once_and_only_when_asked() {
    let setup = Setup::new(|_, _| {});
    let ensure = async |probe: &str| {
        setup.put("probe", probe);
        let sending = std::cell::Cell::new(false);
        let files = setup
            .servers
            .ensure_claude(&setup.target, || sending.set(true))
            .await;
        (files.unwrap(), sending.get())
    };
    let ours = "@vanish os=Linux\n@vanish arch=x86_64\n@vanish running=77\n@vanish version=1.2.0";
    let glibc = format!("{ours}\n@vanish glibc=yes");
    // This app was packaged without them.
    assert_eq!(ensure(&glibc).await, (ClaudeFiles::NotOurs, false));

    setup.put("claude.tar.zst", "node and the worker");
    let sha = digest("node and the worker");
    let connection = setup.servers.connect(&setup.target).await.unwrap();
    assert!(setup.lines("claude").is_empty());
    assert_eq!(ensure(ours).await, (ClaudeFiles::Unsupported, false));
    let newer = glibc.replace("1.2.0", "1.3.0");
    assert_eq!(ensure(&newer).await, (ClaudeFiles::NotOurs, false));
    let external = "@vanish os=Linux\n@vanish arch=x86_64\n@vanish external=4000\n\
                    @vanish version=1.2.0\n@vanish glibc=yes";
    assert_eq!(ensure(external).await, (ClaudeFiles::NotOurs, false));
    let present = format!("{glibc}\n@vanish claude={sha}");
    assert_eq!(ensure(&present).await, (ClaudeFiles::Present, false));
    assert!(setup.lines("claude").is_empty());

    assert_eq!(ensure(&glibc).await, (ClaudeFiles::Sent, true));
    assert_eq!(setup.lines("claude"), [format!("19 1.2.0 {sha}")]);
    // The tunnel stayed.
    assert!(answers(&connection).await);
    setup.servers.close_all().await;
}
