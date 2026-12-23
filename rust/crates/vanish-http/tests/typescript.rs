//! The app's TypeScript client code against this server. Needs Node 26 and the repository's
//! `node_modules` (`VANISH_REPO` names another checkout): `cargo test --features ts-client`.
#![cfg(feature = "ts-client")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::*;

#[tokio::test(flavor = "multi_thread")]
async fn the_typescript_client_connects_and_calls() {
    let live = live().await;
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/peer/client.mjs");
    let output = tokio::process::Command::new("node")
        .arg(script)
        .arg(format!("http://{}", live.local))
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(std::time::Duration::from_secs(60), output)
        .await
        .expect("node did not finish")
        .expect("node did not start");
    let printed = String::from_utf8_lossy(&output.stdout);
    print!("{printed}");
    assert!(
        output.status.success(),
        "{printed}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        printed
            .lines()
            .filter(|line| line.starts_with("ok "))
            .count(),
        4
    );
}
