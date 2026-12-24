//! A new version of Vanish, asked for as the app does, from the real program and a fake `gh`.
#![cfg(debug_assertions)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[path = "../../vanish-github/tests/common/mod.rs"]
mod github;

use common::{Folders, Program};
use github::Fake;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

const APP: &str = "x-vanish-app: 1\r\n";

fn start(folders: &Folders, fake: &Fake) -> Program {
    let gh = format!("gh{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(github::fake_gh(), folders.path(&gh)).unwrap();
    folders.start_with(|command| {
        command
            .env_remove("VANISH_REPLAY")
            .env("VANISH_FAKE_PROGRAMS", folders.root.path())
            .env("FAKE_GH_DIR", fake.dir.path());
    })
}

fn sum(bytes: &[u8]) -> String {
    let sum = Sha256::digest(bytes);
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A release with these files. GitHub says of each what is true, but for `missing` bytes more.
fn release(fake: &Fake, files: &[(&str, &[u8])], missing: usize) {
    let mut routes = Vec::new();
    let mut assets = Vec::new();
    for (id, (name, bytes)) in files.iter().enumerate() {
        std::fs::write(fake.dir.path().join(name), bytes).unwrap();
        assets.push(json!({
            "id": id, "name": name, "state": "uploaded", "size": bytes.len() + missing,
            "digest": format!("sha256:{}", sum(bytes)),
        }));
        let path = format!("repos/RusticStack/Vanish/releases/assets/{id}");
        routes.push(json!({ "when": [path], "file": name }));
    }
    let release = json!({ "tag_name": "v1.2.0", "assets": assets });
    routes.push(json!({ "when": ["releases/latest"], "body": release }));
    routes.push(json!({ "when": ["releases/tags/v1.2.0"], "body": release }));
    fake.routes(Value::Array(routes)).unwrap();
}

fn manifest(archive: &[u8]) -> Vec<u8> {
    json!({ "id": "app", "version": "1.2.0", "platforms": { "windows-x86_64": {
        "url": "https://github.com/RusticStack/Vanish/releases/download/v1.2.0/Vanish.zip",
        "size": archive.len(), "sha256": sum(archive),
    } } })
    .to_string()
    .into_bytes()
}

fn body(answer: &str) -> &str {
    answer.split_once("\r\n\r\n").unwrap().1
}

#[test]
fn the_files_of_a_release_arrive_from_the_byte_asked_for() {
    let (folders, fake) = (Folders::new(), Fake::new().unwrap());
    let archive: Vec<u8> = (0..300_000_u32).map(|at| b'a' + (at % 23) as u8).collect();
    let about = manifest(&archive);
    release(
        &fake,
        &[("latest.json", &about), ("Vanish.zip", &archive)],
        0,
    );
    let program = start(&folders, &fake);

    let (status, answer) = program.http("GET", "/api/update/latest/latest.json", APP);
    assert_eq!(status, 200, "{answer}");
    assert_eq!(body(&answer).as_bytes(), about);
    let (status, answer) = program.http("GET", "/api/update/v1.2.0/Vanish.zip", APP);
    assert_eq!(status, 200, "{answer:.300}");
    assert!(body(&answer).as_bytes() == archive);
    let rest = format!("{APP}Range: bytes=299990-\r\n");
    let (status, answer) = program.http("GET", "/api/update/v1.2.0/Vanish.zip", &rest);
    assert_eq!(status, 206);
    assert!(
        answer
            .to_lowercase()
            .contains("content-range: bytes 299990-299999/300000")
    );
    assert_eq!(body(&answer).as_bytes(), &archive[299_990..]);

    // Nothing but the files of a release, and nothing for a page in a browser.
    let asked = fake.calls().len();
    for path in [
        "/api/update/latest",
        "/api/update/v1.2.0/../x",
        "/api/update/a%2Fb/x",
    ] {
        assert_eq!(program.http("GET", path, APP).0, 404, "{path}");
    }
    assert_ne!(
        program.http("GET", "/api/update/latest/latest.json", "").0,
        200
    );
    assert_eq!(fake.calls().len(), asked);
}

#[test]
fn what_is_wrong_with_a_release_is_said_in_a_sentence() {
    let (folders, fake) = (Folders::new(), Fake::new().unwrap());
    let program = start(&folders, &fake);
    let said = || {
        let (status, answer) = program.http("GET", "/api/update/latest/latest.json", APP);
        (status, body(&answer).to_owned())
    };

    // As `gh` does when nobody is signed in.
    let hint = "To get started with GitHub CLI, please run:  gh auth login";
    fake.routes(json!([{ "when": ["releases"], "exit": 4, "stderr": hint }]))
        .unwrap();
    let (status, message) = said();
    assert_eq!(status, 403);
    assert!(message.contains("not signed in"), "{message}");

    fake.routes(json!([{ "when": ["releases"], "status": 404, "body": {} }]))
        .unwrap();
    assert_eq!(said().0, 404);

    // The archive is not the one that the release was made with.
    let about = manifest(b"another");
    release(
        &fake,
        &[("latest.json", &about), ("Vanish.zip", b"archive")],
        0,
    );
    let (status, message) = said();
    assert_eq!(status, 502);
    assert!(message.contains("Vanish.zip"), "{message}");

    release(
        &fake,
        &[
            ("latest.json", &manifest(b"archive")),
            ("Vanish.zip", b"archive"),
        ],
        5,
    );
    assert_eq!(said().0, 502);
    // Cut off: the app must not take it for the whole file.
    let (_, answer) = program.http("GET", "/api/update/latest/Vanish.zip", APP);
    assert!(answer.to_lowercase().contains("content-length: 12"));
    assert_eq!(body(&answer), "archive");
}
