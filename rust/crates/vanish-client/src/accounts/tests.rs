//! Each change against the server's own settings: what is saved, what its programs then get and
//! what the page shows after it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use vanish_contracts::{ServerProvider, ServerUpdateSettingsInput};
use vanish_http::secrets::SecretStore;
use vanish_settings::settings::Settings;

use super::*;

struct Server {
    settings: Settings,
    config: ServerConfig,
    _folder: tempfile::TempDir,
}

impl Server {
    fn new(patch: Value) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let secrets = SecretStore::open(folder.path().join("secrets")).unwrap();
        let settings = Settings::new(folder.path().join("settings.json"), secrets);
        let mut config: ServerConfig =
            serde_json::from_str(include_str!("../../tests/fixtures/server-config.json")).unwrap();
        config.providers = vec![
            program("claudeAgent", "claudeAgent", &[]),
            program("codex", "codex", &[]),
            program("antigravity", "antigravity", &[]),
        ];
        let mut server = Self {
            settings,
            config,
            _folder: folder,
        };
        server.patch(patch);
        server
    }

    fn patch(&mut self, patch: Value) {
        self.settings
            .update(&serde_json::from_value(patch).unwrap())
            .unwrap();
        self.show();
    }

    fn show(&mut self) {
        let held = self.settings.get().unwrap();
        // The same settings, in the type they have in the config.
        let shown = serde_json::to_value(self.settings.for_client(&held).unwrap()).unwrap();
        self.config.settings = serde_json::from_value(shown).unwrap();
    }

    /// Takes a request over the wire, as the server does.
    fn take(&mut self, input: ServerUpdateSettingsInput) {
        let patch = serde_json::from_value(serde_json::to_value(&input.patch).unwrap()).unwrap();
        match &input.provider_instance_mutation {
            Some(mutation) => self.settings.update_provider_instance(mutation, &patch),
            None => self.settings.update(&patch),
        }
        .unwrap();
        self.show();
    }

    fn add(&mut self, agent: Agent, name: &str) -> String {
        let (id, input) = add(&self.config, agent, name, None).unwrap();
        self.take(input);
        id.as_str().to_owned()
    }

    fn change(&mut self, id: &str, next: Change) {
        self.take(change(&self.config, id, next).unwrap());
    }

    fn change_models(&mut self, id: &str, next: ModelChange) {
        self.take(change_models(&self.config, id, next).unwrap());
    }

    /// The account as its program is started, secrets filled in.
    fn started(&self, id: &str) -> Value {
        let held = serde_json::to_value(&*self.settings.get().unwrap()).unwrap();
        held["providerInstances"][id].clone()
    }

    fn slugs(&self, id: &str) -> Vec<String> {
        self.models(id)
            .into_iter()
            .map(|model| model.slug)
            .collect()
    }

    fn models(&self, id: &str) -> Vec<Model> {
        models(&self.config, provider(&self.config, id).unwrap())
    }
}

fn program(id: &str, driver: &str, slugs: &[&str]) -> ServerProvider {
    let models: Vec<Value> = slugs
        .iter()
        .map(|slug| json!({"slug": slug, "name": slug.to_uppercase(), "isCustom": false, "capabilities": null}))
        .collect();
    read(json!({
        "instanceId": id, "driver": driver, "enabled": true, "installed": true, "version": "1.0.0",
        "status": "ready", "auth": {"status": "authenticated"}, "checkedAt": "2026-01-01T00:00:00.000Z",
        "models": models,
    }))
}

fn read(value: Value) -> ServerProvider {
    serde_json::from_value(value).unwrap()
}

fn variable(name: &str, value: &str, sensitive: bool) -> Variable {
    Variable {
        name: name.into(),
        value: value.into(),
        sensitive,
    }
}

#[test]
fn an_added_account_never_shares_an_id_or_a_sign_in_folder() {
    let mut server = Server::new(json!({"providerInstances": {
        "claudeAgent_old": {"driver": "claudeAgent", "config": {"homePath": "C:\\Users\\me\\.claude-accounts\\team"}},
    }}));
    let folder = |server: &Server, id: &str, key: &str| server.started(id)["config"][key].clone();

    let work = server.add(Agent::Claude, "  Work & Home ");
    assert_eq!(work, "claudeAgent_work_home");
    assert_eq!(
        folder(&server, &work, "homePath"),
        "~/.claude-accounts/work_home"
    );
    assert_eq!(server.started(&work)["displayName"], "Work & Home");
    let again = server.add(Agent::Claude, "work home");
    assert_eq!(
        folder(&server, &again, "homePath"),
        "~/.claude-accounts/work_home_2"
    );
    // Another account uses this folder under a name of its own.
    let team = server.add(Agent::Claude, "Team");
    assert_eq!(
        folder(&server, &team, "homePath"),
        "~/.claude-accounts/team_2"
    );

    let codex = server.add(Agent::Codex, "Work");
    assert_eq!(
        folder(&server, &codex, "shadowHomePath"),
        "~/.codex-accounts/work"
    );
    assert_eq!(folder(&server, &codex, "homePath"), json!(null));
    let antigravity = server.add(Agent::Antigravity, "Work");
    assert_eq!(server.started(&antigravity)["config"], json!(null));

    let long = "a".repeat(80);
    for name in ["日本", "", long.as_str(), long.as_str()] {
        server.add(Agent::Antigravity, name);
    }
}

#[test]
fn a_saved_secret_is_never_shown_and_stays_until_it_is_replaced() {
    let mut server = Server::new(json!({}));
    let id = "antigravity";
    server.change(
        id,
        Change {
            environment: Some(vec![
                variable("TOKEN", "hidden-1", true),
                variable("LEVEL", "debug", false),
            ]),
            settings: Some(
                [
                    ("apiKey".into(), "hidden-2".into()),
                    ("binaryPath".into(), "agy".into()),
                ]
                .into(),
            ),
            ..Change::default()
        },
    );
    let shown = serde_json::to_string(&server.config.settings).unwrap();
    assert!(!shown.contains("hidden-"), "the client was sent a secret");
    assert_eq!(
        environment(&server.config, id),
        [
            variable("TOKEN", "", true),
            variable("LEVEL", "debug", false)
        ]
    );
    assert_eq!(settings(&server.config, id)["apiKey"], SAVED);

    // Saving something else sends back what the page shows.
    let mut variables = environment(&server.config, id);
    variables[1].value = "info".into();
    let mut fields = settings(&server.config, id);
    fields.insert("binaryPath".into(), "agy2".into());
    server.change(
        id,
        Change {
            environment: Some(variables),
            settings: Some(fields),
            ..Change::default()
        },
    );
    server.change(
        id,
        Change {
            name: Some("Mine".into()),
            ..Change::default()
        },
    );
    let started = server.started(id);
    assert_eq!(started["environment"][0]["value"], "hidden-1");
    assert_eq!(started["environment"][1]["value"], "info");
    assert_eq!(started["config"]["apiKey"], "hidden-2");
    assert_eq!(started["config"]["binaryPath"], "agy2");

    server.change(
        id,
        Change {
            environment: Some(vec![variable("TOKEN", "hidden-3", true)]),
            settings: Some(BTreeMap::new()),
            ..Change::default()
        },
    );
    let started = server.started(id);
    assert_eq!(started["environment"].as_array().unwrap().len(), 1);
    assert_eq!(started["environment"][0]["value"], "hidden-3");
    assert_eq!(started["config"].get("apiKey"), None);
}

#[test]
fn a_change_keeps_what_the_page_does_not_show() {
    let config = json!({"setupMode": "existing", "homePath": "~/.codex", "customModels": ["own"], "enabled": false});
    let mut server = Server::new(json!({"providerInstances": {
        "codex_a": {"driver": "codex", "accentColor": "#ff0000", "usageAccess": "denied", "config": config},
    }}));
    assert_eq!(
        settings(&server.config, "codex_a"),
        [("homePath".into(), "~/.codex".into())].into()
    );
    assert!(!may_read_usage(&server.config, "codex_a"));

    server.change(
        "codex_a",
        Change {
            enabled: Some(true),
            settings: Some([("binaryPath".into(), "codex2".into())].into()),
            ..Change::default()
        },
    );
    let started = server.started("codex_a");
    assert_eq!(started["accentColor"], "#ff0000");
    assert_eq!(started["enabled"], true);
    assert_eq!(
        started["config"],
        json!({"setupMode": "existing", "customModels": ["own"], "binaryPath": "codex2"})
    );

    server.change(
        "codex_a",
        Change {
            color: Some(None),
            usage_access: Some(true),
            ..Change::default()
        },
    );
    assert_eq!(server.started("codex_a").get("accentColor"), None);
    assert!(may_read_usage(&server.config, "codex_a"));
}

#[test]
fn a_project_does_without_an_account_and_keeps_its_other_settings() {
    let mut server = Server::new(json!({"projectSettingsOverrides": {
        "lantern": {"defaultAutoPull": true},
    }}));
    let own = |server: &Server| {
        let held = serde_json::to_value(&*server.settings.get().unwrap()).unwrap();
        held["projectSettingsOverrides"].clone()
    };
    let work = server.add(Agent::Claude, "Work");
    for (project, id) in [
        ("lantern", "codex"),
        ("lantern", &*work),
        ("orchard", &*work),
    ] {
        server.take(use_in_project(&server.config, id, project, false).unwrap());
    }
    assert_eq!(off_in(&server.config, "codex"), ["lantern"]);
    assert_eq!(off_in(&server.config, &work), ["lantern", "orchard"]);
    assert_eq!(own(&server)["lantern"]["defaultAutoPull"], true);

    for project in ["lantern", "orchard"] {
        server.take(use_in_project(&server.config, &work, project, true).unwrap());
    }
    assert!(off_in(&server.config, &work).is_empty());
    assert_eq!(off_in(&server.config, "codex"), ["lantern"]);
    assert_eq!(own(&server).get("orchard"), None);
}

#[test]
fn a_first_account_is_reset_and_an_added_one_is_gone() {
    let mut server = Server::new(json!({}));
    assert!(!is_changed(&server.config, "codex"));
    server.change(
        "codex",
        Change {
            name: Some("Mine".into()),
            ..Change::default()
        },
    );
    assert!(is_changed(&server.config, "codex"));
    server.take(remove(&server.config, "codex").unwrap());
    assert!(!is_changed(&server.config, "codex"));

    let added = server.add(Agent::Codex, "Work");
    server.take(remove(&server.config, &added).unwrap());
    assert!(!is_changed(&server.config, &added));
    assert_eq!(remove(&server.config, &added), Err(AccountError::Gone));
    assert_eq!(
        change(&server.config, &added, Change::default()),
        Err(AccountError::Gone)
    );
}

#[test]
fn models_are_ordered_hidden_and_starred_within_their_group() {
    let mut server = Server::new(json!({}));
    let id = "claudeAgent";
    server.config.providers[0] = program(id, id, &["a", "b", "c", "d"]);
    server.change_models(
        id,
        ModelChange::Favorite {
            slug: "c".into(),
            favorite: true,
        },
    );
    server.change_models(
        id,
        ModelChange::Hide {
            slugs: vec!["a".into()],
            hidden: true,
        },
    );
    assert_eq!(server.slugs(id), ["c", "b", "d", "a"]);

    server.change_models(
        id,
        ModelChange::Move {
            slug: "b".into(),
            down: true,
        },
    );
    assert_eq!(server.slugs(id), ["c", "d", "b", "a"]);
    // Neither past the favorites nor among the hidden ones.
    server.change_models(
        id,
        ModelChange::Move {
            slug: "d".into(),
            down: false,
        },
    );
    server.change_models(
        id,
        ModelChange::Move {
            slug: "b".into(),
            down: true,
        },
    );
    server.change_models(
        id,
        ModelChange::Move {
            slug: "c".into(),
            down: false,
        },
    );
    assert_eq!(server.slugs(id), ["c", "d", "b", "a"]);

    // A new version of the program does not list the favorite any more.
    server.config.providers[0] = program(id, id, &["a", "b", "d"]);
    assert_eq!(server.slugs(id), ["c", "d", "b", "a"]);
    server.change_models(
        id,
        ModelChange::Favorite {
            slug: "c".into(),
            favorite: false,
        },
    );
    server.change_models(
        id,
        ModelChange::Hide {
            slugs: vec!["a".into(), "b".into()],
            hidden: false,
        },
    );
    assert_eq!(server.slugs(id), ["d", "b", "a"]);
}

#[test]
fn an_own_model_is_added_named_and_removed() {
    let mut server = Server::new(json!({}));
    let id = "codex";
    let effort = json!({"optionDescriptors": [
        {"id": "reasoningEffort", "label": "Reasoning", "type": "select", "options": [{"id": "low", "label": "Low"}]},
        {"id": "fastMode", "label": "Fast", "type": "boolean"},
    ]});
    let mut value = serde_json::to_value(program(id, id, &["gpt", "mini"])).unwrap();
    value["models"][0]["capabilities"] = effort;
    value["models"][1]["capabilities"] = json!({"optionDescriptors": []});
    server.config.providers[1] = read(value);
    let notes = |server: &Server| -> Vec<_> {
        server
            .models(id)
            .into_iter()
            .map(|model| model.notes)
            .collect()
    };
    assert_eq!(notes(&server), [vec!["Fast mode"], vec!["No reasoning"]]);

    server.change_models(id, ModelChange::Add { slug: "own".into() });
    assert_eq!(server.started(id)["config"]["customModels"], json!(["own"]));
    let twice = change_models(&server.config, id, ModelChange::Add { slug: "gpt".into() });
    assert_eq!(twice, Err(AccountError::ModelExists));

    let edit = |name: &str, from: Option<&str>| ModelChange::Edit {
        slug: "own".into(),
        name: name.into(),
        options_from: from.map(str::to_owned),
    };
    server.change_models(id, edit("My model", Some("gpt")));
    server.change_models(
        id,
        ModelChange::Favorite {
            slug: "own".into(),
            favorite: true,
        },
    );
    let own = server.models(id).remove(0);
    assert_eq!(
        (own.name.as_str(), own.is_custom, own.favorite),
        ("My model", true, true)
    );
    assert_eq!(own.options_from.as_deref(), Some("gpt"));
    server.change_models(id, edit("", None));
    assert_eq!(server.started(id)["config"]["customModels"], json!(["own"]));

    server.change_models(id, ModelChange::Remove { slug: "own".into() });
    assert_eq!(server.slugs(id), ["gpt", "mini"]);
}

#[test]
fn new_chats_start_with_the_chosen_account() {
    let mut server = Server::new(json!({}));
    let second = server.add(Agent::Claude, "Second");
    server.config.providers[0] = program("claudeAgent", "claudeAgent", &["a", "b"]);
    server
        .config
        .providers
        .push(program(&second, "claudeAgent", &["a", "b"]));
    server.change_models(
        "claudeAgent",
        ModelChange::Hide {
            slugs: vec!["a".into()],
            hidden: true,
        },
    );

    server.take(set_default(&server.config, Some("claudeAgent")).unwrap());
    assert_eq!(
        default_model(&server.config, "claudeAgent").as_deref(),
        Some("B")
    );
    // The same model on another account of the vendor's.
    server.take(set_default(&server.config, Some(&second)).unwrap());
    assert_eq!(default_model(&server.config, &second).as_deref(), Some("B"));
    assert_eq!(default_model(&server.config, "claudeAgent"), None);

    assert_eq!(
        set_default(&server.config, Some("codex")),
        Err(AccountError::NoModel)
    );
    server.take(set_default(&server.config, None).unwrap());
    assert_eq!(default_model(&server.config, &second), None);
}

#[test]
fn an_update_is_offered_only_to_a_version_that_works() {
    let shown = |fields: Value| {
        let mut value = serde_json::to_value(program("codex", "codex", &[])).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        update(&read(value)).map(|update| {
            (
                update.version,
                update.can_update,
                update.required,
                update.command,
                update.target,
            )
        })
    };
    let advisory = |status: &str| {
        json!({"status": status, "currentVersion": "1.0.0", "latestVersion": "2.0.0", "updateCommand": "codex update",
            "canUpdate": true, "canInstallVersion": true, "checkedAt": null, "message": null})
    };
    let compatibility = |status: &str, latest: &str, recommended: Value| {
        json!({"status": status, "currentVersion": "1.0.0", "latestVersionStatus": latest, "message": "Too old.",
            "recommendedVersion": recommended, "recommendedRange": null, "severity": "warning"})
    };
    let newest = Some("2.0.0".to_owned());
    let command = Some("codex update".to_owned());
    assert_eq!(shown(json!({})), None);
    assert_eq!(shown(json!({"versionAdvisory": advisory("current")})), None);
    assert_eq!(
        shown(json!({"versionAdvisory": advisory("behind_latest")})),
        Some((newest.clone(), true, false, command.clone(), None))
    );
    let behind = |known: Value| {
        shown(json!({"versionAdvisory": advisory("behind_latest"), "compatibilityAdvisory": known}))
    };
    assert_eq!(
        behind(compatibility("supported", "broken", json!(null))),
        None
    );
    assert_eq!(
        behind(compatibility("unsupported", "supported", json!(null))),
        Some((newest, true, true, command, None))
    );
    // The recommended version goes before the newest, which the vendor's own command would bring.
    let recommended = Some("1.5.0".to_owned());
    assert_eq!(
        behind(compatibility("graceful", "broken", json!("1.5.0"))),
        Some((recommended.clone(), true, false, None, recommended))
    );
    assert_eq!(
        behind(compatibility("broken", "broken", json!(null))),
        Some((None, false, true, None, None))
    );
    let broken = json!({"version": null, "status": "error", "message": "Missing optional dependency @openai/codex-win32-x64",
        "versionAdvisory": advisory("unknown")});
    assert!(shown(broken).is_some_and(|(_, can_update, required, ..)| can_update && required));
}
