//! A new version of Vanish, asked for as the app does, from the real program and invented releases.
#![cfg(debug_assertions)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[path = "common/releases.rs"]
mod releases;

use common::{Folders, Program};
use releases::{Answer, Releases};

const APP: &str = "x-vanish-app: 1\r\n";

fn start(folders: &Folders, releases: &Releases) -> Program {
    folders.start_with(|command| {
        command.env("VANISH_FAKE_RELEASES", releases.address());
    })
}

fn body(answer: &str) -> &str {
    answer.split_once("\r\n\r\n").unwrap().1
}

#[test]
fn the_files_of_a_release_arrive_from_the_byte_asked_for() {
    let (folders, releases) = (Folders::new(), Releases::new());
    let archive: Vec<u8> = (0..300_000_u32).map(|at| b'a' + (at % 23) as u8).collect();
    releases.publish("v1.2.0", "latest.json", Answer::Bytes(b"{}".to_vec()));
    releases.publish("v1.2.0", "Vanish.zip", Answer::Bytes(archive.clone()));
    let program = start(&folders, &releases);

    let (status, answer) = program.http("GET", "/api/update/latest/latest.json", APP);
    assert_eq!(status, 200, "{answer}");
    assert_eq!(body(&answer), "{}");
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

    // Nothing in a request tells who asks.
    let asked = releases.asked();
    assert_eq!(asked.len(), 3 + 2 + 2);
    for request in &asked {
        for line in request.lines().skip(1) {
            let line = line.to_lowercase();
            let known = [
                "host: 127.0.0.1",
                "accept: */*",
                "user-agent: vanish",
                "range: bytes=",
            ];
            assert!(known.iter().any(|known| line.starts_with(known)), "{line}");
            assert!(!line.starts_with("user-agent") || line == "user-agent: vanish");
        }
    }

    // Nothing but the files of a release, and nothing for a page in a browser.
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
    assert_eq!(releases.asked().len(), asked.len());
}

#[test]
fn what_is_wrong_with_a_release_is_said_in_a_sentence() {
    let (folders, releases) = (Folders::new(), Releases::new());
    let program = start(&folders, &releases);
    let said = |name: &str| {
        let (status, answer) = program.http("GET", &format!("/api/update/latest/{name}"), APP);
        (status, body(&answer).to_owned())
    };

    let nothing = "GitHub has no release of Vanish yet.".to_owned();
    assert_eq!(said("latest.json"), (404, nothing));
    // The app knows this sentence.
    let unsigned = "The newest release of Vanish has no latest.json.sig.".to_owned();
    assert_eq!(said("latest.json.sig"), (404, unsigned));
    releases.publish("v1", "latest.json", Answer::Status(503));
    let (status, message) = said("latest.json");
    assert_eq!(status, 502);
    assert!(message.contains("503"), "{message}");
    releases.publish(
        "v1",
        "latest.json",
        Answer::Bytes(vec![b' '; 1024 * 1024 + 1]),
    );
    assert_eq!(said("latest.json").0, 502);

    // Another host is not asked, not even on this computer.
    let elsewhere = Releases::new();
    elsewhere.put("/files/latest.json", Answer::Bytes(b"{}".to_vec()));
    let address = format!("{}/files/latest.json", elsewhere.origin);
    releases.publish("v1", "latest.json", Answer::To(address));
    let (status, message) = said("latest.json");
    assert_eq!(status, 502);
    assert!(message.contains("elsewhere"), "{message}");
    assert!(elsewhere.asked().is_empty());
    releases.publish(
        "v1",
        "latest.json",
        Answer::To("/files/latest.json".to_owned()),
    );
    assert_eq!(said("latest.json").0, 502);

    // Cut off: the app must not take it for the whole file. So large that its start is sent on
    // before its end is missed.
    let archive = vec![b'a'; 2_000_000];
    releases.publish("v1", "Vanish.zip", Answer::CutOff(archive, 5));
    let (_, answer) = program.http("GET", "/api/update/latest/Vanish.zip", APP);
    assert!(answer.to_lowercase().contains("content-length: 2000005"));
    assert!(body(&answer).len() < 2_000_005);
}
