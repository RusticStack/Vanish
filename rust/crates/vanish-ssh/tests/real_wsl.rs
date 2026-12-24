//! The real server in a WSL distribution of this computer that is there for such tests. It is put
//! into the home folder of the default user, used, and removed again. Never name one that somebody
//! uses.
//!
//! `VANISH_TEST_DISTRIBUTION=… VANISH_SERVER_BIN=…/linux-x64/vanish cargo test -p vanish-ssh
//! --test real_wsl -- --ignored --nocapture`

#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use vanish_ssh::{
    ClaudeFiles, ServerBinaries, ServerInstall, SshError, SshOptions, SshServers, SshTarget,
    Stopped, TunnelState,
};

async fn environment(port: u16) -> serde_json::Value {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs VANISH_TEST_DISTRIBUTION and VANISH_SERVER_BIN"]
async fn the_real_server_is_installed_used_and_removed_in_wsl() {
    let program = PathBuf::from(std::env::var_os("VANISH_SERVER_BIN").unwrap());
    let name = std::env::var("VANISH_TEST_DISTRIBUTION").unwrap();
    assert!(vanish_ssh::distributions().await.contains(&name));
    let with_claude = program.with_file_name("claude.tar.zst").is_file();
    let install = ServerInstall {
        binaries: ServerBinaries {
            version: "0.0.1-test".to_owned(),
            linux_x64: Some(program),
            linux_arm64: None,
        },
        launcher_id: Some("00112233445566778899aabbccddeeff".to_owned()),
    };
    let servers = SshServers::new(SshOptions::default(), install).unwrap();

    let gone = SshTarget::distribution("vanish-no-such-distribution");
    let error = servers.connect(&gone).await.unwrap_err();
    assert!(matches!(error, SshError::BadConfig(_)), "{error:?}");

    let there = SshTarget::distribution(&name);
    let before = servers.test(&there).await.unwrap();
    println!("{before:?}");
    let started = Instant::now();
    let connection = servers.connect(&there).await.unwrap();
    println!("installed and started after {:?}", started.elapsed());
    let port = connection.local_port();
    let first = environment(port).await;
    assert_eq!(first["platform"]["os"], "linux", "{first}");

    let started = Instant::now();
    for _ in 0..100 {
        environment(port).await;
    }
    println!("a request takes {:?}", started.elapsed() / 100);
    let many = (0..64).map(|_| tokio::spawn(environment(port)));
    for answer in many.collect::<Vec<_>>() {
        assert_eq!(
            answer.await.unwrap()["environmentId"],
            first["environmentId"]
        );
    }

    if with_claude {
        let started = Instant::now();
        let files = servers.ensure_claude(&there, || println!("sending")).await;
        assert_eq!(files.unwrap(), ClaudeFiles::Sent);
        println!("what Claude needs is there after {:?}", started.elapsed());
    }

    servers.disconnect(&there).await;
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err()
    );
    let started = Instant::now();
    let connection = servers.connect(&there).await.unwrap();
    println!("found again after {:?}", started.elapsed());
    let again = environment(connection.local_port()).await;
    assert_eq!(again["environmentId"], first["environmentId"]);

    // Without a word to this program: as when the person ends the distribution.
    let mut states = connection.state();
    let ended = std::process::Command::new("wsl.exe")
        .args(["--terminate", &name])
        .status();
    assert!(ended.unwrap().success());
    let started = Instant::now();
    let back = async {
        states
            .wait_for(|state| matches!(state, TunnelState::Reconnecting { .. }))
            .await
            .unwrap();
        states
            .wait_for(|state| matches!(state, TunnelState::Connected(_)))
            .await
            .unwrap();
    };
    tokio::time::timeout(Duration::from_secs(90), back)
        .await
        .unwrap();
    println!("back after its end within {:?}", started.elapsed());
    let again = environment(connection.local_port()).await;
    assert_eq!(again["environmentId"], first["environmentId"]);

    assert_eq!(servers.remove(&there).await.unwrap(), Stopped::Stopped);
    let after = servers.test(&there).await.unwrap();
    println!("{after:?}");
    servers.close_all().await;
}
