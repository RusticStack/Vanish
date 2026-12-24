//! The commands a person or a script types, with the real program and a real server.
#![cfg(not(feature = "ts-client"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;

use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::Folders;
use serde_json::Value;

const REPLY: [&str; 4] = ["--provider", "devReplay", "--model", "reply"];

#[derive(Debug)]
struct Said {
    code: i32,
    out: String,
    err: String,
}

impl Said {
    #[track_caller]
    fn ok(self) -> String {
        assert_eq!(self.code, 0, "{self:?}");
        self.out.trim_end().to_owned()
    }

    #[track_caller]
    fn json(self) -> Value {
        // Whoever reads it as a program gets nothing else.
        serde_json::from_str(&self.out).unwrap_or_else(|error| panic!("{error}: {self:?}"))
    }
}

struct Shell {
    folders: Folders,
}

impl Shell {
    fn new() -> Self {
        Self {
            folders: Folders::new(),
        }
    }

    fn vanish(&self, words: &[&str]) -> Said {
        self.vanish_in("home", words, "")
    }

    fn vanish_in(&self, folder: &str, words: &[&str], input: &str) -> Said {
        let mut command = self.folders.command(words);
        command
            .env("VANISH_HOME", self.folders.path("data"))
            .current_dir(self.folders.path(folder))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        Said {
            code: output.status.code().unwrap(),
            out: String::from_utf8(output.stdout).unwrap(),
            err: String::from_utf8(output.stderr).unwrap(),
        }
    }
}

#[test]
fn a_script_works_with_projects_and_threads() {
    let shell = Shell::new();
    let none = shell.vanish(&["thread", "list", "--json"]);
    assert_eq!((none.code, none.out.as_str()), (1, ""));
    assert!(
        none.err.contains("No running Vanish server uses"),
        "{none:?}"
    );

    let program = shell.folders.start();
    let project = shell.folders.path("project");
    let project = project.to_str().unwrap();
    let nowhere = shell.vanish_in("project", &["thread", "list"], "");
    assert_eq!(nowhere.code, 1, "{nowhere:?}");
    let added = shell.vanish_in(
        "home",
        &["project", "add", "../project", "--title", "One"],
        "",
    );
    assert!(added.ok().contains("(One)"));
    let twice = shell.vanish(&["project", "add", project]);
    assert!(
        twice.code == 1 && twice.err.contains("already"),
        "{twice:?}"
    );
    let projects = shell.vanish(&["project", "list", "--json"]).json();
    assert_eq!(projects[0]["title"], "One");
    let id = projects[0]["id"].as_str().unwrap();
    shell.vanish(&["project", "rename", project, "Two"]).ok();
    assert!(
        shell
            .vanish(&["project", "list"])
            .ok()
            .starts_with(&format!("{id}  Two  "))
    );

    // A folder inside the project is enough to name it.
    std::fs::create_dir(Path::new(project).join("inner")).unwrap();
    let words = [
        &["thread", "start", ".", "-", "--wait", "--json"][..],
        &REPLY,
    ]
    .concat();
    let started = shell.vanish_in("project/inner", &words, "Good morning\nand good night");
    assert_eq!(started.code, 0, "{started:?}");
    let started = started.json();
    assert_eq!(started["status"], "completed", "{started}");
    let reply = started["reply"].as_str().unwrap();
    // The agent is told that no person typed it.
    assert!(reply.starts_with("You wrote: [Vanish: "), "{reply}");
    assert!(
        reply.ends_with("\n\nGood morning\nand good night"),
        "{reply}"
    );
    let thread = started["threadId"].as_str().unwrap();

    let again = shell
        .vanish(&["thread", "send", thread, "Again", "--wait"])
        .ok();
    assert!(
        again.starts_with("You wrote: ") && again.ends_with("\n\nAgain"),
        "{again}"
    );
    let listed = shell.vanish_in("project", &["thread", "list"], "").ok();
    assert!(
        listed.starts_with(thread) && listed.ends_with("Good morning"),
        "{listed}"
    );
    let shown = shell
        .vanish(&["thread", "show", thread, "--messages", "2", "--json"])
        .json();
    let texts: Vec<&str> = shown["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["Again", again.as_str()]);
    let shown = shell.vanish(&["thread", "show", thread]).ok();
    assert!(
        shown.contains("devReplay/reply") && shown.contains("[assistant]"),
        "{shown}"
    );

    // A run that asks something ends the wait with a code of its own; the next message answers.
    let ask = [
        "thread",
        "configure",
        thread,
        "--provider",
        "devReplay",
        "--model",
        "question",
    ];
    assert_eq!(shell.vanish(&ask).ok(), "devReplay/question");
    let asked = shell.vanish(&["thread", "send", thread, "Ask me", "--wait", "--json"]);
    assert_eq!(asked.code, 2, "{asked:?}");
    assert_eq!(asked.json()["status"], "waiting");
    let answered = shell.vanish(&["thread", "send", thread, "UI flexibility", "--wait"]);
    assert!(answered.ok().contains("complete"));

    let kept = shell.vanish(&["project", "remove", project]);
    assert!(kept.code == 1 && kept.err.contains("--force"), "{kept:?}");
    shell.vanish(&["project", "remove", id, "--force"]).ok();
    assert_eq!(
        shell.vanish(&["project", "list", "--json"]).out.trim(),
        "[]"
    );
    program.end();
}

#[test]
fn a_script_runs_a_workflow() {
    let shell = Shell::new();
    let files = shell.folders.path("data").join("workflows");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::create_dir_all(shell.folders.path("data").join("userdata")).unwrap();
    let settings = shell
        .folders
        .path("data")
        .join("userdata")
        .join("settings.json");
    std::fs::write(settings, r#"{"workflowsEnabled":true}"#).unwrap();
    let ship = "asks: { ship: Ship it? }
steps:
  - id: ok
    ask: Ship ${{ input.tag }}?
    kind: ship
    choices: [yes, no]
result: ${{ steps.ok.output.choice }}
";
    std::fs::write(files.join("ship.yaml"), ship).unwrap();
    let program = shell.folders.start();
    let start = ["workflow", "start", "ship", "--input", r#"{"tag":"v1"}"#];
    let unnamed = shell.vanish(&start);
    assert!(
        unnamed.code == 1 && unnamed.err.contains("--key"),
        "{unnamed:?}"
    );
    let named = [&start[..], &["--key", "one", "--json"]].concat();
    let first = shell.vanish(&named).json();
    let run = first["run"]["runId"].as_str().unwrap().to_owned();
    assert_eq!(shell.vanish(&named).json()["run"]["runId"], run.as_str());

    let began = Instant::now();
    while shell.vanish(&["workflow", "questions", "--json"]).json()[0]["runId"] != run.as_str() {
        assert!(began.elapsed() < Duration::from_secs(60), "it asks nothing");
    }
    let half = shell.vanish(&["workflow", "signal", "1", "--run", &run]);
    assert!(half.code == 1 && half.err.contains("--wait"), "{half:?}");
    let answer = r#"{"choice":"yes"}"#;
    let sent = shell.vanish(&["workflow", "signal", answer, "--run", &run, "--wait", "ok"]);
    assert_eq!(sent.ok(), "Delivered.");
    let shown = loop {
        let shown = shell.vanish(&["workflow", "show", &run]).ok();
        if shown.lines().next().unwrap().contains("completed") {
            break shown;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "{shown}");
    };
    assert!(shown.ends_with("\"yes\""), "{shown}");
    let ended = shell.vanish(&["workflow", "cancel", &run]);
    assert!(ended.err.contains("nothing to cancel"), "{ended:?}");
    let listed = shell.vanish(&["workflow", "list", "--status", "completed", "--limit", "1"]);
    assert!(listed.ok().starts_with(&run));
    program.end();
}

#[test]
fn the_computer_is_looked_after_with_and_without_a_server() {
    let shell = Shell::new();
    assert!(shell.vanish(&["doctor"]).ok().contains("no database"));
    let program = shell.folders.start();
    assert!(
        shell
            .vanish(&["doctor", "--fix"])
            .ok()
            .starts_with("Database: ")
    );
    shell.vanish(&["environment", "name", "Workshop"]).ok();
    assert_eq!(shell.vanish(&["environment", "name"]).ok(), "Workshop");
    let both = shell.vanish(&["environment", "name", "x", "--reset"]);
    assert_eq!(both.code, 1, "{both:?}");
    let tokens = shell.vanish(&["usage", "tokens"]).json();
    assert_eq!(tokens["totalTokens"], 0, "{tokens}");
    let cost = shell
        .vanish(&[
            "usage",
            "cost",
            "--since",
            "2026-01-01",
            "--until",
            "2026-01-31",
        ])
        .json();
    assert_eq!(
        (&cost["costKind"], &cost["sinceDay"]),
        (&"api-equivalent".into(), &"2026-01-01".into())
    );
    assert!(shell.vanish(&["usage", "limits"]).json()["accounts"].is_array());
    let wrong = shell.vanish(&["usage", "cost", "--since", "2026-02-30"]);
    assert!(
        wrong.code == 1 && wrong.err.contains("2026-02-30"),
        "{wrong:?}"
    );
    let status = shell.vanish(&["service", "status", "--json"]).json();
    assert_eq!(status["installed"], false);
    assert_eq!(status["server"]["pid"], program.child.id());
    program.end();

    assert!(
        shell
            .vanish(&["doctor", "--fix"])
            .ok()
            .starts_with("Database: ")
    );
    shell.vanish(&["environment", "name", "--reset"]).ok();
    std::fs::write(
        shell.folders.path("data").join("userdata/settings.json"),
        "{ not JSON",
    )
    .unwrap();
    assert!(shell.vanish(&["doctor"]).ok().contains("is not in use"));
}

#[test]
fn help_and_mistakes_are_told_apart() {
    let shell = Shell::new();
    let help = shell.vanish(&["--help"]).ok();
    for word in [
        "vanish serve",
        "vanish thread",
        "vanish service",
        "vanish FOLDER",
    ] {
        assert!(help.contains(word), "{word} in {help}");
    }
    assert!(
        shell
            .vanish(&["thread"])
            .ok()
            .contains("vanish thread start")
    );
    assert!(
        shell
            .vanish(&["thread", "start", "--help"])
            .ok()
            .contains("--worktree")
    );
    let unknown = shell.vanish(&["pair"]);
    assert!(
        unknown.code != 0 && unknown.err.contains("pair"),
        "{unknown:?}"
    );
    let option = shell.vanish(&["thread", "list", "--jsno"]);
    assert!(
        option.code == 1 && option.err.contains("--jsno"),
        "{option:?}"
    );
    let missing = shell.vanish(&["./nowhere"]);
    assert!(
        missing.code == 1 && missing.err.contains("nowhere"),
        "{missing:?}"
    );
}
