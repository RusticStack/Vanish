//! A local gt with two instances and a call log. Reads only the test folder.
use std::env;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{Value, json};

const FIRST: &str = "https://git.example:3080/Code";
const OTHER: &str = "https://git.example:3080/code";

fn main() -> ExitCode {
    let Some(dir) = env::var_os("FAKE_GT_DIR").map(PathBuf::from) else {
        return ExitCode::from(2);
    };
    let args: Vec<_> = env::args().skip(1).collect();
    if env::var("GITEA_CLI_ERROR_FORMAT").as_deref() != Ok("json")
        || env::var_os("GITEA_CLI_NO_UPDATE_NOTIFIER").is_none()
        || env::var_os("GITEA_TOKEN").is_some()
        || env::var_os("GITEA_CLI_USER").is_some()
        || !args.iter().any(|arg| arg == "--no-input")
    {
        return ExitCode::from(2);
    }
    let command = args.join(" ");
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"));
    if let Ok(mut log) = log {
        let _ = log.write_all(format!("{}\n", json!(format!("gt {command}"))).as_bytes());
    }
    let flag = |name: &str| {
        args.windows(2)
            .find(|pair| pair[0] == name)
            .map_or("", |pair| pair[1].as_str())
    };
    let host = flag("--host");
    if command.starts_with("--version ") {
        println!("gt version 2.3.0\nbuilt with Go");
        return ExitCode::SUCCESS;
    }
    let mut code = 0;
    let selector = flag("--repo");
    let file = |name: &str| fs::read_to_string(dir.join(name)).unwrap_or_default();
    let ready = |key: &str| {
        let Ok(port) = file(&format!("hold-{key}")).parse::<u16>() else {
            return true;
        };
        std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .and_then(|mut gate| std::io::Read::read_exact(&mut gate, &mut [0]))
            .is_ok()
    };
    let sha = file("feature");
    let row = |number: u64| {
        let state = match file("state").as_str() {
            "merged" => "merged",
            "closed" => "closed",
            _ => "open",
        };
        json!({
            "number":number,"url":format!("{host}/{selector}/pulls/{number}"),
            "title":"Test on Gitea","draft":false,"state":state,"author":"owner","mergeable":true,
            "head":if number==1 {"feature"} else {"other"},"base":"main","head_sha":sha,"head_repo":selector,
            "updated_at":"2026-03-19T13:15:15Z","comments":if dir.join("many-comments").exists() {500} else {1},
            "review_decision": flag("--json").contains("review_decision").then_some("approved"),
            "merged_at": (state == "merged").then_some("2026-03-19T13:15:15Z")
        })
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let data: Value = match args.as_slice() {
        [
            "auth",
            "status",
            "--json",
            "host,user,active,credential_available,verified,error",
            ..,
        ] => {
            if dir.join("auth-failed").exists() {
                eprintln!("hidden-test-secret");
                return ExitCode::from(1);
            }
            if dir.join("logout").exists() {
                json!([])
            } else if dir.join("partial-status").exists() {
                json!([{"host":FIRST, "active":true}])
            } else {
                json!([
                    {"host":FIRST, "user":"wrong","active":false,"credential_available":true},
                    {"host":FIRST, "user":"local","active":true,"credential_available":true,"verified":null},
                    {"host":OTHER, "user":"guest","active":true,"credential_available":true,"verified":true},
                    {"host":"https://revoked.example", "user":"x","active":true,"credential_available":true,"verified":false,"error":"hidden-test-secret"}
                ])
            }
        }
        ["config", "get", "ssh_host", ..] if host == FIRST || host == OTHER => {
            if dir.join("ssh-unavailable").exists() {
                return ExitCode::from(1);
            }
            let default = (host == FIRST) != dir.join("swap-ssh").exists();
            let primary = if dir.join("github-alias").exists() {
                "github-work"
            } else {
                "ssh.example"
            };
            json!({"ssh_host": if default || dir.join("duplicate-ssh").exists() {primary} else {"ssh.example:2202"}})
        }
        _ if !matches!((host, flag("--user")), (FIRST, "local") | (OTHER, "guest"))
            || selector != "o/r" =>
        {
            eprintln!("hidden-test-secret");
            return ExitCode::from(3);
        }
        _ if dir.join("offline").exists() => {
            eprintln!("https://user:hidden-test-secret@git.example");
            return ExitCode::from(1);
        }
        ["repo", "view", ..] => {
            json!({"full_name":selector,"url":format!("{host}/{selector}"),"ssh_url":"git@ssh.example:o/r.git","clone_url":format!("{host}/{selector}.git"),"default_branch":"main"})
        }
        ["pr", "list", ..]
            if !flag("--json").contains("review_decision")
                && !flag("--json").contains("merged_by") =>
        {
            if !ready("list") {
                return ExitCode::from(2);
            }
            if dir.join("change-ssh").exists() {
                let _ = fs::write(dir.join("swap-ssh"), "");
            }
            json!([row(1), row(2)])
        }
        ["pr", "view", number, ..] => {
            if !ready(number) {
                return ExitCode::from(2);
            }
            row(number.parse().unwrap_or_default())
        }
        ["issue", "view", ..] => json!({"title":"Test on Gitea","body":"A body"}),
        ["pr", "checks", number, ..] => {
            let failed = *number == "2";
            code = if failed { 1 } else { 8 };
            let sha = if dir.join("changed-head").exists() {
                "new"
            } else {
                &sha
            };
            json!([{"name":"build","sha":sha,"state":if failed {"failure"} else {"pending"},"url":"https://checks.example?secret=hidden-test-secret"}])
        }
        ["pr", "comment", "list", ..] if dir.join("many-comments").exists() => {
            let page = flag("--page").parse::<u64>().unwrap_or_default();
            if page > 10 {
                if dir.join("overflow").exists() {
                    json!([{}])
                } else {
                    json!([])
                }
            } else {
                json!((0..50).map(|id| json!({"id": (page-1)*50+id, "author":"team", "body":"Hello", "created_at":"2026-03-19T13:10:15Z"})).collect::<Vec<_>>())
            }
        }
        ["pr", "comment", "list", ..] if dir.join("comments-offline").exists() => {
            return ExitCode::from(1);
        }
        ["pr", "comment", "list", ..] => {
            json!([{"id":21,"author":"team","body":"Hello","created_at":"2026-03-19T13:10:15Z"}])
        }
        ["pr", "review", "list", ..] => {
            json!([{"id":21,"author":"team","state":"APPROVED","submitted_at":"2026-03-19T13:11:15Z","comments_count":1}])
        }
        ["pr", "review", "comments", ..] => {
            json!([{"id":21,"path":"src/lib.rs","author":"team","body":"Here","created_at":"2026-03-19T13:11:16Z"}])
        }
        ["api", "repos/o/r", ..] => json!({"permissions":{"admin":!dir.join("no-admin").exists()}}),
        ["api", "repos/o/r/push_mirrors", ..] => {
            json!([{"remote_address":"https://u:hidden-test-secret@github.com/o/r.git","last_error":"Authentication refused hidden-test-secret"}])
        }
        _ => return ExitCode::from(9),
    };
    println!("{data}");
    ExitCode::from(code)
}
