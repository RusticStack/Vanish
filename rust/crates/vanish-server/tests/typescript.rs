//! Today's TypeScript client against the real program. Needs Node 26 and a checkout of the old
//! repository with its `node_modules`:
//! `VANISH_REPO=<checkout> cargo test -p vanish-server --features ts-client --test typescript`.
#![cfg(feature = "ts-client")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;

use std::process::Command;

#[test]
fn the_typescript_client_works_with_the_server() {
    let folders = common::Folders::new();
    let program = folders.start();
    let output = Command::new("node")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/typescript/client.mjs"
        ))
        .arg(format!("http://127.0.0.1:{}", program.port))
        .arg(folders.path("project"))
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{printed}{errors}");
    assert_eq!(
        printed
            .lines()
            .filter(|line| line.starts_with("ok "))
            .count(),
        6,
        "{printed}"
    );
    program.end();
}
