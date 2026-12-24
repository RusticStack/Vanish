//! The engine against the server's own way of applying a patch.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use vanish_contracts::ServerSettings;

use super::{SaveState, Scope, Settings, Source};
use crate::{CommandError, ServerKey};

fn key(name: &str) -> ServerKey {
    ServerKey::new(name)
}

fn project(id: &str) -> Scope {
    Scope::Project {
        server: key("pc"),
        project: id.into(),
    }
}

/// The client beside one server that answers as the real one does.
struct Pair {
    client: Settings,
    server: Value,
}

impl Pair {
    fn new(patch: Value) -> Self {
        let built_in = serde_json::to_value(ServerSettings::default()).unwrap();
        let mut pair = Self {
            client: Settings::default(),
            server: vanish_settings::settings::patch::apply(&built_in, &patch),
        };
        pair.push(true);
        pair
    }

    fn push(&mut self, connected: bool) {
        let settings: ServerSettings = serde_json::from_value(self.server.clone()).unwrap();
        self.client
            .set_server(key("pc"), connected, Some(&settings));
    }

    /// Takes the next save as the server does; `false` when there is none.
    fn take(&mut self) -> bool {
        let Some(save) = self.client.next_save(&key("pc")) else {
            return false;
        };
        let patch = serde_json::to_value(&save.patch).unwrap();
        self.server = vanish_settings::settings::patch::apply(&self.server, &patch);
        self.client.saved(&key("pc"), save.id, Ok(()));
        true
    }

    fn value(&self, scope: &Scope, path: &str) -> (Value, Source) {
        let state = self.client.state(scope, path).unwrap();
        (state.value, state.source)
    }
}

#[test]
fn a_change_shows_at_once_and_is_what_the_server_then_has() {
    let all = Scope::AllServers;
    let model = json!({"instanceId": "codex", "model": "gpt-5.5"});
    let cases = [
        (&all, "keepAwakeWhileAgentsWork", json!(false)),
        (&all, "sidebarAutoSettleAfterDays", json!(null)),
        (&all, "sidebarAutoSettleAfterDays", json!(30)),
        (&all, "worktreeSubmodules", json!("none")),
        (&all, "defaultModelSelection", model.clone()),
        (&all, "storageCleanup.logsAfterDays", json!(14)),
        (&all, "storageCleanup.worktreeOnMerge", json!(true)),
        (&all, "sourceControlWritingStyle.mode", json!("custom")),
        (
            &all,
            "observability.otlpLogsUrl",
            json!("http://localhost:4318"),
        ),
        (&all, "eagerMcpServers.docs", json!(true)),
        (&all, "disabledAgentMcpServers.docs", json!(true)),
        (&all, "disabledSkills.review", json!(true)),
        (
            &all,
            "mcpServers.docs",
            json!({"enabled": true, "transport": {"type": "stdio", "command": "docs", "args": [], "env": []}}),
        ),
        (
            &project("a"),
            "defaultRuntimeMode",
            json!("approval-required"),
        ),
        (&project("a"), "defaultModelSelection", json!(null)),
        (&project("a"), "sourceControlWriterModelSelection", model),
        (&project("a"), "storageCleanup.worktreeAfterDays", json!(3)),
        (
            &project("a"),
            "sourceControlWritingStyle.mode",
            json!("custom"),
        ),
        (&project("a"), "disabledSkills.review", json!(false)),
    ];
    let mut pair = Pair::new(json!({}));
    for (scope, path, value) in cases {
        pair.client.set(scope, path, value.clone());
        let shown = pair.value(scope, path);
        assert_eq!(shown.0, value, "{path} before the save");
        assert!(pair.take(), "{path} is saved");
        assert_eq!(pair.value(scope, path), shown, "{path} once taken");
        pair.push(true);
        assert_eq!(pair.value(scope, path), shown, "{path} from the server");
        assert!(!pair.take(), "{path} is saved once");
    }
}

#[test]
fn a_reset_goes_back_to_what_is_inherited_and_leaves_no_trace() {
    let mut pair = Pair::new(
        json!({"branchNamePrefix": "me", "sourceControlWritingStyle": {"mode": "custom"}}),
    );
    let before = pair.server["projectSettingsOverrides"].clone();
    let a = project("a");
    for (path, value, inherited) in [
        (
            "branchNamePrefix",
            json!("a"),
            (json!("me"), Source::Server),
        ),
        (
            "defaultRuntimeMode",
            json!("approval-required"),
            (json!("full-access"), Source::BuiltIn),
        ),
        (
            "sourceControlWritingStyle.customInstructions",
            json!("short"),
            (json!(""), Source::BuiltIn),
        ),
        (
            "storageCleanup.worktreeOnMerge",
            json!(true),
            (json!(false), Source::BuiltIn),
        ),
        (
            "disabledSkills.review",
            json!(true),
            (json!(false), Source::BuiltIn),
        ),
    ] {
        pair.client.set(&a, path, value.clone());
        pair.take();
        pair.push(true);
        assert_eq!(pair.value(&a, path), (value, Source::Project), "{path}");
        let everywhere = pair.client.state(&Scope::AllServers, path).unwrap();
        assert_eq!(
            everywhere.overridden_in,
            [(key("pc"), "a".to_owned())],
            "{path}"
        );
        pair.client.reset(&a, path);
        assert_eq!(pair.value(&a, path), inherited, "{path}");
        pair.take();
        pair.push(true);
        assert_eq!(pair.value(&a, path), inherited, "{path}");
        assert_eq!(pair.server["projectSettingsOverrides"], before, "{path}");
    }
    pair.client.reset(&Scope::AllServers, "branchNamePrefix");
    pair.take();
    let built_in = ServerSettings::default().branch_name_prefix;
    assert_eq!(pair.server["branchNamePrefix"], json!(built_in));
}

#[test]
fn a_project_shows_where_its_value_comes_from() {
    let mut pair = Pair::new(json!({}));
    let a = project("a");
    let path = "worktreeSubmodules";
    for scope in [&a, &Scope::AllServers] {
        assert_eq!(
            pair.value(scope, path),
            (json!("recursive"), Source::BuiltIn)
        );
        let all = pair.client.layers(scope, path);
        assert_eq!(all, [(Source::BuiltIn, json!("recursive"))]);
    }
    pair.client
        .set_project_file(&key("pc"), "a", Some(json!({"worktreeSubmodules": "none"})));
    assert_eq!(pair.value(&a, path), (json!("none"), Source::ProjectFile));
    pair.client
        .set(&Scope::AllServers, path, json!("top-level"));
    assert_eq!(pair.value(&a, path), (json!("top-level"), Source::Server));
    pair.client.set(&a, path, json!("recursive"));
    assert_eq!(pair.value(&a, path), (json!("recursive"), Source::Project));
    let from: Vec<_> = pair
        .client
        .layers(&a, path)
        .into_iter()
        .map(|layer| layer.0)
        .collect();
    assert_eq!(
        from,
        [
            Source::BuiltIn,
            Source::ProjectFile,
            Source::Server,
            Source::Project
        ]
    );

    let whole = pair.client.state(&a, "keepAwakeWhileAgentsWork").unwrap();
    assert!(whole.server_only);
    pair.client
        .set(&a, "keepAwakeWhileAgentsWork", json!(false));
    assert_eq!(pair.value(&a, "keepAwakeWhileAgentsWork").0, json!(true));
}

#[test]
fn a_change_made_while_the_server_is_away_waits_for_it() {
    let mut pair = Pair::new(json!({}));
    let path = "snoozeLimitedThreads";
    let save = |pair: &Pair| pair.client.state(&Scope::AllServers, path).unwrap().save;
    pair.push(false);
    pair.client.set(&Scope::AllServers, path, json!(true));
    assert_eq!(save(&pair), SaveState::Waiting);
    assert!(!pair.take());
    pair.push(true);
    let sent = pair.client.next_save(&key("pc")).unwrap();
    assert_eq!(save(&pair), SaveState::Saving);
    // The line breaks before the answer: it is sent again.
    pair.push(false);
    pair.client
        .saved(&key("pc"), sent.id, Err(CommandError::ConnectionLost));
    assert_eq!(save(&pair), SaveState::Waiting);
    pair.push(true);
    assert!(pair.take());
    assert_eq!(save(&pair), SaveState::Saved);
    assert_eq!(pair.server[path], json!(true));
}

#[test]
fn a_refused_change_stays_until_it_is_retried_or_dropped() {
    let mut pair = Pair::new(json!({}));
    let all = Scope::AllServers;
    let refuse = |pair: &mut Pair| {
        let sent = pair.client.next_save(&key("pc")).unwrap();
        let error = CommandError::Refused {
            tag: None,
            message: "No room.".into(),
        };
        pair.client.saved(&key("pc"), sent.id, Err(error));
    };
    pair.client.set(&all, "worktreesDirectory", json!("D:/x"));
    refuse(&mut pair);
    let state = pair.client.state(&all, "worktreesDirectory").unwrap();
    assert_eq!(
        (state.value, state.save),
        (json!("D:/x"), SaveState::Failed("No room.".into()))
    );
    // Another setting still saves, and does not carry the refused one along.
    pair.client.set(&all, "fastWorktreeCheckout", json!(true));
    assert!(pair.take());
    assert_eq!(pair.server["worktreesDirectory"], json!(""));
    pair.client.retry(&all, "worktreesDirectory");
    refuse(&mut pair);
    pair.client.discard(&all, "worktreesDirectory");
    assert_eq!(
        pair.value(&all, "worktreesDirectory"),
        (json!(""), Source::BuiltIn)
    );
}

#[test]
fn only_the_newest_of_quick_changes_is_sent_after_the_one_on_its_way() {
    let mut pair = Pair::new(json!({}));
    let all = Scope::AllServers;
    let path = "sidebarAutoSettleAfterDays";
    pair.client.set(&all, path, json!(8));
    let first = pair.client.next_save(&key("pc")).unwrap();
    for days in 9..20 {
        pair.client.set(&all, path, json!(days));
    }
    assert!(pair.client.next_save(&key("pc")).is_none(), "one at a time");
    pair.client.saved(&key("pc"), first.id, Ok(()));
    assert_eq!(pair.value(&all, path).0, json!(19));
    assert!(pair.take());
    assert!(!pair.take());
    assert_eq!(pair.server[path], json!(19));
}

#[test]
fn servers_that_differ_are_mixed_and_a_change_goes_to_both() {
    let mut pair = Pair::new(json!({}));
    let other = ServerSettings {
        auto_resume_limited_threads: true,
        ..ServerSettings::default()
    };
    pair.client.set_server(key("laptop"), true, Some(&other));
    let state = |pair: &Pair| {
        pair.client
            .state(&Scope::AllServers, "autoResumeLimitedThreads")
            .unwrap()
    };
    assert!(state(&pair).mixed);
    pair.client
        .set(&Scope::AllServers, "autoResumeLimitedThreads", json!(true));
    assert!(!state(&pair).mixed);
    assert!(pair.client.next_save(&key("pc")).is_some());
    // The laptop has it already; saying it again changes nothing.
    assert!(pair.client.next_save(&key("laptop")).is_some());
}
