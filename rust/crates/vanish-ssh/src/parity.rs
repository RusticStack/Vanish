//! What the TypeScript original answers (tests/fixtures/generate.mjs) against this crate.

use serde_json::{Value, json};

use crate::error::{agent_signing_failed, host_key_message, is_auth_failure};
use crate::ssh::apply_resolved;
use crate::{SshTarget, discover_hosts};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../tests/fixtures/parity.json")).unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

#[test]
fn discovers_the_same_hosts() {
    for scenario in fixtures()["discovery"].as_array().unwrap() {
        let home = tempfile::tempdir().unwrap();
        for (name, content) in scenario["files"].as_object().unwrap() {
            let file = home.path().join(".ssh").join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text(content)).unwrap();
        }
        let hosts = discover_hosts(home.path()).unwrap();
        assert_eq!(
            serde_json::to_value(hosts).unwrap(),
            scenario["hosts"],
            "{}",
            scenario["name"]
        );
    }
}

#[test]
fn reads_typed_targets_the_same_way() {
    for case in fixtures()["manual"].as_array().unwrap() {
        let input = case["input"].as_array().unwrap();
        let parsed = SshTarget::parse(text(&input[0]), text(&input[1]), text(&input[2]));
        match parsed {
            Ok(target) => {
                assert_eq!(
                    serde_json::to_value(&target).unwrap(),
                    case["ok"],
                    "{input:?}"
                );
                assert_eq!(target.to_string(), text(&case["shown"]), "{input:?}");
            }
            Err(error) => assert_eq!(json!(error.to_string()), case["error"], "{input:?}"),
        }
    }
}

#[test]
fn reads_ssh_g_the_same_way() {
    for case in fixtures()["resolve"].as_array().unwrap() {
        let mut target = SshTarget::parse("devbox", "", "").unwrap();
        apply_resolved(&mut target, text(&case["stdout"]));
        assert_eq!(serde_json::to_value(target).unwrap(), case["target"]);
    }
}

#[test]
fn tells_the_same_failures_apart() {
    let fixtures = fixtures();
    for case in fixtures["failures"].as_array().unwrap() {
        let stderr = text(&case["text"]);
        assert_eq!(
            json!(is_auth_failure(&stderr.to_lowercase())),
            case["auth"],
            "{stderr}"
        );
        assert_eq!(
            json!(agent_signing_failed(stderr)),
            case["agent"],
            "{stderr}"
        );
    }
    for case in fixtures["hostKey"].as_array().unwrap() {
        let spec = text(&case["hostSpec"]);
        let (user, host) = spec
            .split_once('@')
            .map_or((None, spec), |(user, host)| (Some(user.to_owned()), host));
        let target = SshTarget {
            alias: host.to_owned(),
            hostname: host.to_owned(),
            username: user,
            port: case["port"]
                .as_u64()
                .map(|port| u16::try_from(port).unwrap()),
            wsl: false,
        };
        let stderr = text(&case["stderr"]);
        let message = host_key_message(
            &target,
            stderr,
            stderr.contains("HAS CHANGED"),
            case["platform"] == "win32",
        );
        assert_eq!(message, text(&case["message"]));
    }
}
