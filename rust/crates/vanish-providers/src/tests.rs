//! The registry with the fake programs in `tests/fake`.

use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};
use tempfile::TempDir;
use vanish_contracts::{
    ProviderAuthInteraction as Interaction, ProviderAuthState, ProviderAuthStatePhase as Phase,
    ProviderInstallState, ProviderInstallStatePhase, ProviderInstanceId, ServerProvider,
    ServerProviderAuthStatus as Auth, ServerProviderState as State,
    ServerProviderUpdateStatus as Update, ServerRefreshProvidersInput, ServerSettings,
};

use crate::autoupdate::{AutoUpdates, Held, Quiet};
use crate::recorded_checks::{environment, fake, fake_claude, scenarios, tests_folder};
use crate::registry::{FolderRequest, OpenSessions, Options, Providers, lock};
use crate::view::{self, ConfigView};

const LONG: Duration = Duration::from_secs(60);

struct Setup {
    folder: TempDir,
    options: Options,
}

fn id(name: &str) -> ProviderInstanceId {
    ProviderInstanceId::new(name).unwrap()
}

/// Settings with these accounts, and the default ones off.
fn settings(accounts: &Value) -> ServerSettings {
    let mut instances = json!({
        "codex": { "driver": "codex", "enabled": false },
        "claudeAgent": { "driver": "claudeAgent", "enabled": false },
        "antigravity": { "driver": "antigravity", "enabled": false },
    });
    for (name, account) in accounts.as_object().unwrap() {
        instances[name] = account.clone();
    }
    serde_json::from_value(json!({ "providerInstances": instances })).unwrap()
}

impl Setup {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| {
            let path = folder.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            path
        };
        let home = path("home");
        let mut env = environment(&home);
        let mut file = |name: &str, file: &str| {
            env.insert(
                name.to_owned(),
                folder.path().join(file).display().to_string(),
            );
        };
        file("FAKE_LOG", "log");
        file("FAKE_SIGN_IN", "signed-in");
        file("FAKE_CODEX", "codex.json");
        file("FAKE_CLAUDE", "claude.json");
        let mut codex = scenarios("codex")[0]["scenario"].clone();
        codex["signInAfter"] = json!(500);
        std::fs::write(folder.path().join("codex.json"), codex.to_string()).unwrap();
        std::fs::write(
            folder.path().join("claude.json"),
            scenarios("claude")[0].to_string(),
        )
        .unwrap();
        let options = Options {
            claude: fake_claude(),
            env,
            folder: home,
            cache: path("cache"),
            profiles: path("profiles"),
            replay: None,
            read_again: None,
            only_in: None,
        };
        Self { folder, options }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn start(&self, accounts: &Value) -> Providers {
        Providers::new(self.options.clone(), &settings(accounts))
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.path("log")).unwrap_or_default()
    }
}

fn codex() -> Value {
    json!({ "driver": "codex", "config": { "binaryPath": fake("codex") } })
}

fn antigravity() -> Value {
    json!({ "driver": "antigravity", "enabled": true, "config": { "binaryPath": fake("agy") } })
}

async fn until(
    providers: &Providers,
    name: &str,
    test: impl Fn(&ServerProvider) -> bool,
) -> ServerProvider {
    let mut snapshots = providers.subscribe();
    let id = id(name);
    let found = tokio::time::timeout(LONG, async {
        loop {
            let found = snapshots
                .borrow_and_update()
                .iter()
                .find(|known| known.instance_id == id)
                .cloned();
            if let Some(found) = found.filter(&test) {
                return found;
            }
            snapshots.changed().await.unwrap();
        }
    });
    found
        .await
        .unwrap_or_else(|_| panic!("{:#?}", providers.snapshot(&id)))
}

/// Follows a sign-in to the state `test` accepts.
async fn state(
    providers: &Providers,
    name: &str,
    client: &str,
    test: impl Fn(&ProviderAuthState) -> bool,
) -> ProviderAuthState {
    let mut states = providers.sign_in_states(&id(name), client);
    tokio::time::timeout(LONG, async {
        loop {
            let state = states.next().await.unwrap();
            if test(&state) {
                return state;
            }
        }
    })
    .await
    .unwrap()
}

fn start(name: &str, method: &str) -> vanish_contracts::ProviderAuthStartInput {
    serde_json::from_value(json!({ "instanceId": name, "methodId": method })).unwrap()
}

#[derive(Default)]
struct Chats(Mutex<Vec<String>>);

impl OpenSessions for Chats {
    fn working<'a>(
        &'a self,
        _: &'a [ProviderInstanceId],
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(async { false })
    }

    fn close<'a>(
        &'a self,
        instances: &'a [ProviderInstanceId],
        detail: &'a str,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        for id in instances {
            lock(&self.0).push(format!("{id}: {detail}"));
        }
        Box::pin(async {})
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_follow_the_settings_and_are_known_after_a_restart() {
    let setup = Setup::new();
    std::fs::write(
        setup.path("signed-in"),
        json!({ "type": "chatgpt", "email": "a@example.invalid", "planType": "plus" }).to_string(),
    )
    .unwrap();
    let providers = setup.start(&json!({ "codex": codex() }));
    let first = providers.snapshot(&id("codex")).unwrap();
    assert_eq!((first.status, first.enabled), (State::Warning, true));
    assert_eq!(
        providers.snapshot(&id("antigravity")).unwrap().status,
        State::Disabled
    );
    providers.check_new();
    let checked = until(&providers, "codex", |provider| {
        provider.status == State::Ready
    })
    .await;
    assert_eq!(checked.auth.email.as_deref(), Some("a@example.invalid"));
    assert!(!checked.models.is_empty());

    // The next start shows what the last one knew, before anything is asked again.
    let cache = setup.path("cache");
    let kept = async {
        while crate::snapshot::read_cache(&cache, &id("codex"))
            .is_none_or(|kept| kept.models.is_empty())
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(LONG, kept).await.unwrap();
    let again = setup.start(&json!({ "codex": codex() }));
    let shown = again.snapshot(&id("codex")).unwrap();
    assert_eq!(
        (shown.status, shown.version, shown.models),
        (checked.status, checked.version, checked.models)
    );

    // A renamed account keeps its program; one with another program starts anew.
    let account = providers.account(&id("codex")).unwrap();
    let mut renamed = codex();
    renamed["displayName"] = json!("Work");
    let mut other = codex();
    std::fs::create_dir(setup.path("other")).unwrap();
    other["config"]["homePath"] = json!(setup.path("other").display().to_string());
    let changes = providers.apply_settings(&settings(
        &json!({ "codex": renamed, "codex_other": other }),
    ));
    assert!(changes.closed.is_empty(), "{changes:?}");
    assert_eq!(
        providers
            .snapshot(&id("codex"))
            .unwrap()
            .display_name
            .as_deref(),
        Some("Work")
    );
    let kept = providers.account(&id("codex")).unwrap();
    assert_eq!(
        kept.codex().unwrap().continuation_key(),
        account.codex().unwrap().continuation_key()
    );
    until(&providers, "codex_other", |provider| {
        provider.status == State::Ready
    })
    .await;

    let changes = providers.apply_settings(&settings(
        &json!({ "codex": { "driver": "codex", "enabled": false } }),
    ));
    assert_eq!(changes.closed.len(), 2, "{changes:?}");
    assert_eq!(
        providers.snapshot(&id("codex")).unwrap().status,
        State::Disabled
    );
    assert_eq!(providers.snapshot(&id("codex_other")), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_this_server_cannot_use_are_shown_with_the_reason() {
    let mut setup = Setup::new();
    let accounts = json!({
        "later": { "driver": "fromTheFuture", "displayName": "Later" },
        "replay": { "driver": "devReplay" },
        "codex": codex(),
    });
    let providers = setup.start(&accounts);
    assert!(
        providers.account(&id("replay")).is_none() && providers.account(&id("codex")).is_some()
    );
    setup.options.replay = Some(Vec::new());
    let providers = setup.start(&accounts);
    assert!(
        providers.account(&id("codex")).is_none(),
        "a replay server starts no program"
    );
    let later = providers.snapshot(&id("later")).unwrap();
    assert!(later.availability.is_some() && later.unavailable_reason.is_some());
    assert!(providers.account(&id("later")).is_none());
    providers.check_new();
    let replay = until(&providers, "replay", |provider| {
        provider.status == State::Ready
    })
    .await;
    assert_eq!(
        (replay.auth.status, replay.supports_text_generation),
        (Auth::Authenticated, Some(false))
    );
    assert!(replay.version_advisory.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_confined_server_uses_nothing_else_and_asks_for_no_updates() {
    let mut setup = Setup::new();
    setup.options.only_in = Some(setup.folder.path().to_owned());
    // The fakes of these tests lie elsewhere, and so does the inherited PATH.
    let mut asked = settings(&json!({ "codex": codex(), "antigravity": antigravity() }));
    asked.enable_provider_update_checks = true;
    let providers = Providers::new(setup.options.clone(), &asked);
    providers.apply_settings(&asked);
    providers.check_new();
    providers.refresh().await;
    assert!(providers.accounts().is_empty());
    let provider = providers.snapshot(&id("codex")).unwrap();
    assert!(
        provider
            .unavailable_reason
            .is_some_and(|reason| reason.contains("its own folder"))
    );
    assert!(!providers.checks_for_updates());
    assert_eq!(setup.log(), "", "a program was started");
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_signs_in_and_out() {
    let setup = Setup::new();
    let providers = setup.start(&json!({ "codex": codex() }));
    let chats = Arc::new(Chats::default());
    providers.use_sessions(chats.clone());
    providers.check_new();
    until(&providers, "codex", |provider| {
        provider.auth.status == Auth::Unauthenticated
    })
    .await;

    let first = state(&providers, "codex", "me", |_| true).await;
    let methods: Vec<String> = first
        .methods
        .unwrap()
        .into_iter()
        .map(|method| method.id)
        .collect();
    providers
        .start_sign_in(&start("codex", &methods[0]), "me")
        .unwrap();
    let asked = state(&providers, "codex", "me", |state| {
        state.phase == Phase::Waiting
    })
    .await;
    let Some(Some(Interaction::DeviceCode(device))) = asked.interaction else {
        panic!("{asked:?}")
    };
    assert_eq!(device.user_code, "ABCD-1234");
    // Codes are for the client that asked for them.
    let other = state(&providers, "codex", "other", |_| true).await;
    assert_eq!(
        (other.authorization_url, other.interaction, other.flow_id),
        (None, Some(None), None)
    );
    let refused = providers
        .start_sign_in(&start("codex", &methods[0]), "other")
        .unwrap_err();
    assert_eq!(refused.detail, "Provider setup is already in progress.");
    let done = state(&providers, "codex", "me", |state| {
        state.phase == Phase::Succeeded
    })
    .await;
    assert_eq!(done.message.as_deref(), Some("Sign-in complete."));
    let provider = providers.snapshot(&id("codex")).unwrap();
    assert_eq!(provider.auth.status, Auth::Authenticated);

    let signed_out = providers.sign_out(&id("codex")).await.unwrap();
    assert_eq!(signed_out.phase, Phase::Idle);
    assert_eq!(
        providers.snapshot(&id("codex")).unwrap().auth.status,
        Auth::Unauthenticated
    );
    assert!(!setup.path("signed-in").exists());
    assert_eq!(*lock(&chats.0), ["codex: Provider sign-in changed."; 2]);

    let key = methods.last().unwrap();
    let started = providers.start_sign_in(&start("codex", key), "me").unwrap();
    let asked = state(&providers, "codex", "me", |state| {
        state.phase == Phase::Waiting
    })
    .await;
    let Some(Some(Interaction::Credentials(field))) = asked.interaction else {
        panic!("{asked:?}")
    };
    let answer = |key: &str| {
        serde_json::from_value(json!({
            "instanceId": "codex",
            "flowId": started.flow_id,
            "interactionId": field.id,
            "response": { "type": "credentials", "values": { "apiKey": key } },
        }))
        .unwrap()
    };
    assert!(
        providers
            .respond_to_sign_in(answer("bad-key"), "other")
            .await
            .is_err()
    );
    providers
        .respond_to_sign_in(answer("bad-key"), "me")
        .await
        .unwrap();
    let failed = state(&providers, "codex", "me", |state| {
        state.phase == Phase::Failed
    })
    .await;
    assert_eq!(
        failed.message.as_deref(),
        Some("Codex did not accept the API key.")
    );
    assert!(!format!("{failed:?}").contains("bad-key"));
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_signs_in_with_a_pasted_code() {
    let setup = Setup::new();
    let account = json!({ "driver": "claudeAgent", "config": { "binaryPath": fake("claude") } });
    let providers = setup.start(&json!({ "claudeAgent": account }));
    let first = state(&providers, "claudeAgent", "me", |_| true).await;
    let method = &first.methods.unwrap()[0].id;
    let started = providers
        .start_sign_in(&start("claudeAgent", method), "me")
        .unwrap();
    let flow = started.flow_id.unwrap();
    state(&providers, "claudeAgent", "me", |state| {
        state.phase == Phase::Waiting
    })
    .await;
    let cancelled = providers
        .cancel_sign_in(&id("claudeAgent"), &flow, "me")
        .unwrap();
    assert_eq!(cancelled.phase, Phase::Cancelled);
    assert!(!setup.path("signed-in").exists());

    let started = providers
        .start_sign_in(&start("claudeAgent", method), "me")
        .unwrap();
    let flow = started.flow_id.unwrap();
    let asked = state(&providers, "claudeAgent", "me", |state| {
        state.phase == Phase::Waiting
    })
    .await;
    assert!(
        asked
            .authorization_url
            .unwrap()
            .starts_with("https://claude.ai/")
    );
    providers
        .complete_sign_in(&id("claudeAgent"), &flow, "the-code", "me")
        .await
        .unwrap();
    state(&providers, "claudeAgent", "me", |state| {
        state.phase == Phase::Succeeded
    })
    .await;
    assert!(setup.path("signed-in").exists());
    providers.sign_out(&id("claudeAgent")).await.unwrap();
    assert!(!setup.path("signed-in").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_start_that_fails_is_tried_again() {
    let mut setup = Setup::new();
    let cold = setup.path("started-once").display().to_string();
    setup.options.env.insert("FAKE_COLD".to_owned(), cold);
    let providers = setup.start(&json!({ "antigravity": antigravity() }));
    providers.check_new();
    let failed = until(&providers, "antigravity", |provider| {
        provider.status == State::Error
    })
    .await;
    assert!(failed.message.unwrap().contains("local health check"));
    let checked = until(&providers, "antigravity", |provider| {
        provider.version.is_some()
    })
    .await;
    assert_eq!(checked.status, State::Warning);
    assert_eq!(setup.log(), "start --version\nstart --version\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_signs_in_and_lists_its_models() {
    let setup = Setup::new();
    let providers = setup.start(&json!({ "antigravity": antigravity() }));
    providers.check_new();
    let checked = until(&providers, "antigravity", |provider| {
        provider.version.is_some()
    })
    .await;
    assert_eq!(checked.version.as_deref(), Some("1.5.30"));
    assert_eq!(
        setup.log(),
        "start --version\n",
        "a check starts no session"
    );

    let failed = providers
        .refresh_models(&id("antigravity"))
        .await
        .unwrap_err();
    assert!(!failed.is_empty());
    assert_eq!(
        providers.snapshot(&id("antigravity")).unwrap().auth.status,
        Auth::Unauthenticated
    );

    let input = serde_json::from_value(json!({ "instanceId": "antigravity" })).unwrap();
    let started = providers.start_sign_in(&input, "me").unwrap();
    let asked = state(&providers, "antigravity", "me", |state| {
        state.phase == Phase::Waiting
    })
    .await;
    assert!(
        asked
            .authorization_url
            .unwrap()
            .starts_with("https://accounts.google.com/")
    );
    let Some(Some(Interaction::Credentials(field))) = asked.interaction else {
        panic!()
    };
    let answer = |code: &str| {
        serde_json::from_value(json!({
            "instanceId": "antigravity",
            "flowId": started.flow_id,
            "interactionId": field.id,
            "response": { "type": "credentials", "values": { "code": code } },
        }))
        .unwrap()
    };
    let refused = providers
        .respond_to_sign_in(answer("not a code"), "me")
        .await
        .unwrap_err();
    assert!(refused.detail.starts_with("Paste the code"));
    providers
        .respond_to_sign_in(answer("good-code"), "me")
        .await
        .unwrap();
    state(&providers, "antigravity", "me", |state| {
        state.phase == Phase::Succeeded
    })
    .await;
    let provider = providers.snapshot(&id("antigravity")).unwrap();
    assert_eq!(
        (provider.status, provider.auth.status),
        (State::Ready, Auth::Authenticated)
    );
    let models = json!(provider.models);
    assert_eq!(models[0]["slug"], "gemini-a");
    assert_eq!(
        models[0]["capabilities"]["optionDescriptors"][0]["currentValue"],
        "high"
    );
    assert_eq!(models[1]["capabilities"]["optionDescriptors"], json!([]));
    assert_eq!(json!(provider.slash_commands)[0]["name"], "plan");

    assert!(providers.is_sign_out_command(&id("antigravity"), " /logout ", false));
    providers.sign_out(&id("antigravity")).await.unwrap();
    assert_eq!(
        providers.snapshot(&id("antigravity")).unwrap().auth.status,
        Auth::Unauthenticated
    );
    // Only our own file is in the account's folder.
    let folder = providers
        .account(&id("antigravity"))
        .unwrap()
        .antigravity()
        .unwrap()
        .data_folder()
        .unwrap();
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
}

/// Signs in to the default Antigravity account with `code`. Returns how that ended.
async fn sign_in_with(providers: &Providers, code: &str) -> Phase {
    let input = serde_json::from_value(json!({ "instanceId": "antigravity" })).unwrap();
    let started = providers.start_sign_in(&input, "me").unwrap();
    let asked = state(providers, "antigravity", "me", |state| {
        state.phase == Phase::Waiting
    })
    .await;
    let Some(Some(Interaction::Credentials(field))) = asked.interaction else {
        panic!()
    };
    let answer = json!({
        "instanceId": "antigravity",
        "flowId": started.flow_id,
        "interactionId": field.id,
        "response": { "type": "credentials", "values": { "code": code } },
    });
    providers
        .respond_to_sign_in(serde_json::from_value(answer).unwrap(), "me")
        .await
        .unwrap();
    let ended = |state: &ProviderAuthState| matches!(state.phase, Phase::Succeeded | Phase::Failed);
    state(providers, "antigravity", "me", ended).await.phase
}

#[tokio::test(flavor = "multi_thread")]
async fn antigravity_uses_the_sign_in_of_the_computer_until_one_is_made_here() {
    let mut setup = Setup::new();
    // Each folder has its own sign-in.
    setup.options.env.remove("FAKE_SIGN_IN");
    let theirs = setup.path("home/.gemini/antigravity-cli");
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(theirs.join("signed-in"), "theirs").unwrap();
    let accounts = json!({ "antigravity": antigravity(), "second": antigravity() });
    let folder = |providers: &Providers, name: &str| {
        let account = providers.account(&id(name)).unwrap();
        account.antigravity().unwrap().data_folder().unwrap()
    };
    let is_ready = |provider: &ServerProvider| provider.status == State::Ready;
    let sessions = || setup.log().matches("session/new\n").count();

    let providers = setup.start(&accounts);
    providers.check_new();
    let ready = until(&providers, "antigravity", is_ready).await;
    assert_eq!(json!(ready.models)[0]["slug"], "gemini-a");
    assert_eq!(folder(&providers, "antigravity"), theirs);
    let second = until(&providers, "second", |provider| provider.version.is_some()).await;
    assert_eq!(second.auth.status, Auth::Unknown);
    assert!(folder(&providers, "second").starts_with(setup.path("profiles")));
    assert_eq!(sessions(), 1);

    providers.sign_out(&id("antigravity")).await.unwrap_err();
    assert_eq!(sign_in_with(&providers, "bad-code").await, Phase::Failed);
    assert_eq!(folder(&providers, "antigravity"), theirs);

    // The next start knows the models without asking.
    let cache = setup.path("cache");
    let kept = async {
        while crate::snapshot::read_cache(&cache, &id("antigravity"))
            .is_none_or(|kept| kept.models.is_empty())
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(LONG, kept).await.unwrap();
    let providers = setup.start(&accounts);
    providers.check_new();
    let account = providers.account(&id("antigravity")).unwrap();
    while !account.is_checked() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    until(&providers, "antigravity", is_ready).await;

    assert_eq!(
        sign_in_with(&providers, "good-code").await,
        Phase::Succeeded
    );
    let ours = folder(&providers, "antigravity");
    assert!(ours.starts_with(setup.path("profiles")));
    assert!(ours.join("signed-in").exists());
    assert_eq!(sessions(), 2);
    assert_eq!(folder(&setup.start(&accounts), "antigravity"), ours);

    providers.sign_out(&id("antigravity")).await.unwrap();
    assert!(!ours.join("signed-in").exists());
    let kept = std::fs::read_to_string(theirs.join("signed-in")).unwrap();
    assert_eq!(kept, "theirs");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mcp_servers_of_antigravity_are_where_its_documentation_says() {
    let setup = Setup::new();
    std::fs::create_dir_all(setup.path("home/.gemini/antigravity-cli")).unwrap();
    let providers = setup.start(&json!({ "antigravity": antigravity() }));
    let account = providers.account(&id("antigravity")).unwrap();
    assert_eq!(
        account.antigravity().unwrap().mcp_config_files().unwrap(),
        [
            setup.path("home/.gemini/config/mcp_config.json"),
            setup.path("home/.gemini/antigravity/mcp_config.json"),
        ]
    );
}

/// `agy` looks for the user's rules and skills only in the folder of the account.
#[tokio::test(flavor = "multi_thread")]
async fn an_antigravity_account_names_the_rules_and_skills_of_the_user() {
    let setup = Setup::new();
    let write = |name: &str, text: &str| {
        let path = setup.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("home/.gemini/config/AGENTS.md", "Be brief.");
    write(
        "home/.gemini/config/rules/git.md",
        "---\ntrigger: always_on\n---\nNo pushing.",
    );
    write(
        "home/.agents/skills/tidy/SKILL.md",
        "---\nname: tidy\n---\nTidy up.",
    );
    let providers = setup.start(&json!({ "antigravity": antigravity() }));
    let account = providers.account(&id("antigravity")).unwrap();
    let account = account.antigravity().unwrap();
    let folder = account.gemini_folder().unwrap();
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok();
    let manifest = |name: &str| -> Value { serde_json::from_str(&read(name).unwrap()).unwrap() };

    account.launch().unwrap();
    let include = "@[.gemini/config/AGENTS.md](~/.gemini/config/AGENTS.md)\n";
    assert_eq!(read("config/AGENTS.md").as_deref(), Some(include));
    assert_eq!(read("AGENTS.md"), None);
    assert_eq!(
        manifest("config/rules.json"),
        json!({ "inherits": [], "entries": [{ "path": "~/.gemini/config/rules" }] })
    );
    assert_eq!(
        manifest("config/skills.json"),
        json!({ "inherits": [], "entries": [{ "path": "~/.agents/skills" }] })
    );

    // What changes counts from the next chat on, and what agy wrote itself stays.
    write("home/.gemini/config/skills.json", "{}");
    std::fs::remove_dir_all(setup.path("home/.gemini/config/rules")).unwrap();
    std::fs::remove_file(setup.path("home/.gemini/config/AGENTS.md")).unwrap();
    let learned = format!("{include}Use tabs.\n");
    std::fs::write(folder.join("config/AGENTS.md"), &learned).unwrap();
    account.launch().unwrap();
    assert_eq!(read("config/AGENTS.md"), Some(learned));
    assert_eq!(read("config/rules.json"), None);
    assert_eq!(
        manifest("config/skills.json"),
        json!({
            "inherits": [{ "path": "~/.gemini/config/skills.json" }],
            "entries": [{ "path": "~/.agents/skills" }],
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_is_read_once_and_sent_on_demand() {
    let setup = Setup::new();
    let providers = setup.start(&json!({ "antigravity": antigravity() }));
    let project = setup.path("project");
    let skill = project.join(".agents/skills/tidy");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: tidy\ndescription: Tidies up\n---\n",
    )
    .unwrap();
    let cwd = project.display().to_string();
    let ask = async || {
        let input = json!({ "instanceId": "antigravity", "cwd": cwd });
        let input: ServerRefreshProvidersInput = serde_json::from_value(input).unwrap();
        let mut answer = providers.refresh_request(&input, None).await.unwrap();
        assert_eq!(answer.providers.len(), 1);
        let account = answer.providers.remove(0);
        assert!(account.models.is_empty(), "the config has them");
        account.workspace_snapshots.unwrap().remove(0)
    };
    let folder = ask().await;
    assert_eq!(
        (folder.cwd.as_str(), folder.skills[0].name.as_str()),
        (cwd.as_str(), "tidy")
    );

    // Known folders are not read again until asked for.
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: tidier\ndescription: Tidies up\n---\n",
    )
    .unwrap();
    assert_eq!(ask().await.skills[0].name, "tidy");
    providers
        .refresh_folder(
            &id("antigravity"),
            FolderRequest {
                cwd: cwd.clone(),
                scan_cwd: None,
                fresh: true,
            },
        )
        .await;
    let all = providers.snapshots();
    let known = all
        .iter()
        .find(|provider| provider.instance_id == id("antigravity"))
        .unwrap();
    assert_eq!(
        known.workspace_snapshots.as_ref().unwrap()[0].skills[0].name,
        "tidier"
    );

    let config = view::for_config(
        &all,
        ConfigView {
            folders_on_demand: true,
        },
    );
    assert!(
        config
            .iter()
            .all(|provider| provider.workspace_snapshots.is_none())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_installation_shows_its_progress_and_can_be_stopped() {
    let setup = Setup::new();
    let bin = setup.path("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let mut options = setup.options.clone();
    let node = crate::process::locate("node", &options.env).unwrap();
    // Without anything the person running the tests has installed.
    let system = if cfg!(windows) {
        let root = options.env["SYSTEMROOT"].clone();
        vec![
            format!("{root}\\System32"),
            format!("{root}\\System32\\WindowsPowerShell\\v1.0"),
        ]
    } else {
        vec!["/bin".to_owned(), "/usr/bin".to_owned()]
    };
    let folders = std::iter::once(bin.clone()).chain(system.into_iter().map(PathBuf::from));
    let path = std::env::join_paths(folders)
        .unwrap()
        .into_string()
        .unwrap();
    options.env.insert("PATH".to_owned(), path);
    let codex = json!({ "driver": "codex" });
    let providers = Providers::new(options, &settings(&json!({ "codex": codex })));
    let ended = async |phase: ProviderInstallStatePhase| -> ProviderInstallState {
        let mut states = providers.install_states(&id("codex")).unwrap();
        tokio::time::timeout(LONG, states.wait_for(|state| state.phase == phase))
            .await
            .unwrap()
            .unwrap()
            .clone()
    };
    let program = if cfg!(windows) { "codex.cmd" } else { "codex" };
    let installer = |ending: &str| {
        let to = bin.join(program).display().to_string();
        let (node, script) = (node.display(), tests_folder().join("fake/codex.mjs"));
        let script = script.display();
        if cfg!(windows) {
            let text = format!("@\"{node}\" \"{script}\" %*");
            format!("'downloading'; Set-Content -LiteralPath '{to}' -Value '{text}'; {ending}")
        } else {
            let text = format!("#!/bin/sh\nexec '{node}' '{script}' \"$@\"");
            format!(
                "echo downloading; cat > '{to}' <<'END'\n{text}\nEND\nchmod +x '{to}'; {ending}"
            )
        }
    };
    *lock(&providers.0.installs.script) = Some(
        if cfg!(windows) {
            "Start-Sleep 60"
        } else {
            "sleep 60"
        }
        .to_owned(),
    );
    let started = providers.start_install(&id("codex")).unwrap();
    let joined = providers.start_install(&id("codex")).unwrap();
    assert_eq!(joined.operation_id, started.operation_id);
    providers
        .cancel_install(&id("codex"), started.operation_id.as_deref().unwrap())
        .unwrap();
    ended(ProviderInstallStatePhase::Cancelled).await;

    *lock(&providers.0.installs.script) = Some(installer("exit 3"));
    providers.start_install(&id("codex")).unwrap();
    let failed = ended(ProviderInstallStatePhase::Failed).await;
    assert!(failed.message.is_some());
    std::fs::remove_file(bin.join(program)).unwrap();

    *lock(&providers.0.installs.script) = Some(installer("exit 0"));
    providers.start_install(&id("codex")).unwrap();
    let done = ended(ProviderInstallStatePhase::Succeeded).await;
    assert_eq!(
        done.installed_version.or(done.version).as_deref(),
        Some("0.179.0"),
        "{:?}",
        done.message
    );
    until(&providers, "codex", |provider| {
        provider.installed && provider.version.is_some()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_is_told_what_changed() {
    let setup = Setup::new();
    let providers = setup.start(&json!({ "codex": codex() }));
    let mut statuses = providers.statuses(ConfigView::default());
    let position = |event: &Value| {
        let sent = event["payload"]["providers"].as_array().unwrap();
        sent.iter()
            .position(|provider| provider["instanceId"] == "codex")
            .unwrap()
    };
    providers.check_new();
    // What a client would show, but for the time of the check.
    let read = |event: &Value| {
        let mut codex = event["payload"]["providers"][position(event)].clone();
        codex.as_object_mut().unwrap().remove("checkedAt");
        codex.as_object_mut().unwrap().remove("usageLimits");
        codex
    };
    let mut last = loop {
        let event = tokio::time::timeout(LONG, statuses.next())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event["type"], "providerStatuses");
        let codex = read(&event);
        if codex["auth"]["status"] == "unauthenticated" {
            break codex;
        }
    };

    // The same answer again is no news.
    providers.refresh_account(&id("codex")).await;
    let quiet = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(event) = statuses.next().await {
            let codex = read(&event);
            assert_ne!(codex, last);
            last = codex;
        }
    });
    assert!(quiet.await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_whose_folder_is_gone_starts_no_program() {
    let setup = Setup::new();
    let account = |name: &str| {
        let mut account = codex();
        account["config"]["homePath"] = json!(setup.path(name).display().to_string());
        account
    };
    let providers =
        setup.start(&json!({ "gone": account("gone"), "new": account(".codex-accounts/new") }));
    providers.check_new();
    let checked = async |name| {
        until(&providers, name, |provider| provider.status == State::Error)
            .await
            .message
            .unwrap()
    };
    let gone = setup.path("gone");
    assert_eq!(
        checked("gone").await,
        format!(
            "Its folder {} no longer exists. Sign in again to use this account.",
            gone.display()
        )
    );
    assert_eq!(
        checked("new").await,
        "Sign in to Codex to use this account."
    );
    providers.refresh().await;
    providers.refresh_usage(None).await;
    assert_eq!((setup.log().as_str(), gone.exists()), ("", false));

    providers
        .start_sign_in(&start("gone", "chatgpt"), "me")
        .unwrap();
    state(&providers, "gone", "me", |state| {
        state.phase == Phase::Succeeded
    })
    .await;
    assert!(gone.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_installed_later_is_found_without_a_clock() {
    static ENV: std::sync::OnceLock<crate::env::Env> = std::sync::OnceLock::new();
    // No such name is on the PATH of whoever runs the tests.
    const NAME: &str = "codex-installed-later";
    let mut setup = Setup::new();
    let bin = setup.path("bin");
    std::fs::create_dir(&bin).unwrap();
    let mut env = setup.options.env.clone();
    crate::env::add_folders(&mut env, [bin.clone()]);
    ENV.set(env).unwrap();
    setup.options.read_again = Some(|| ENV.get().unwrap().clone());
    let mut account = codex();
    account["config"]["binaryPath"] = json!(NAME);
    let providers = setup.start(&json!({ "later": account, "there": codex() }));
    let there = providers.account(&id("there")).unwrap();
    providers.check_new();
    let checked = |provider: &ServerProvider| provider.status == State::Error;
    assert!(!until(&providers, "later", checked).await.installed);
    until(&providers, "there", |provider| provider.installed).await;

    let before = providers.account(&id("later")).unwrap();
    providers.look_again(true).await;
    let still = providers.account(&id("later")).unwrap();
    assert!(Arc::ptr_eq(&before, &still), "there is nothing to check");

    let program = fake("codex");
    if cfg!(windows) {
        let script = format!("@\"{program}\" %*\r\n");
        std::fs::write(bin.join(format!("{NAME}.cmd")), script).unwrap();
    }
    #[cfg(unix)]
    {
        // Not a link: the invented program looks for the rest of itself beside its own name.
        use std::os::unix::fs::PermissionsExt as _;
        let script = bin.join(NAME);
        std::fs::write(&script, format!("#!/bin/sh\nexec '{program}' \"$@\"\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    providers.look_again(true).await;
    let found = until(&providers, "later", |provider| provider.installed).await;
    assert_eq!(found.version.as_deref(), Some("0.179.0"));
    let same = providers.account(&id("there")).unwrap();
    assert!(Arc::ptr_eq(&there, &same), "the others keep what they have");
}

/// Run alone: `cargo test -p vanish-providers -- --ignored --nocapture idle`.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes 80 seconds and needs the process for itself"]
async fn an_idle_registry_uses_no_processor_time() {
    let used = || {
        let script = format!(
            "$p = Get-Process -Id {}; \"$($p.TotalProcessorTime.TotalMilliseconds) $($p.WorkingSet64 / 1MB) $($p.Threads.Count)\"",
            std::process::id()
        );
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap().replace(',', ".");
        let mut numbers = text
            .split_whitespace()
            .map(|number| number.parse::<f64>().unwrap());
        (
            numbers.next().unwrap(),
            numbers.next().unwrap(),
            numbers.next().unwrap(),
        )
    };
    let setup = Setup::new();
    let names: Vec<String> = (0..12).map(|number| format!("codex_{number}")).collect();
    let accounts: serde_json::Map<String, Value> =
        names.iter().map(|name| (name.clone(), codex())).collect();
    let started = std::time::Instant::now();
    let providers = setup.start(&Value::Object(accounts));
    let mut statuses = providers.statuses(ConfigView::default());
    providers.check_new();
    for name in &names {
        until(&providers, name, |provider| {
            provider.auth.status == Auth::Unauthenticated
        })
        .await;
    }
    println!("12 accounts checked in {:?}", started.elapsed());
    while tokio::time::timeout(Duration::from_secs(5), statuses.next())
        .await
        .is_ok()
    {}
    // The programs that answered go away after half a minute.
    tokio::time::sleep(Duration::from_secs(35)).await;
    // The first look starts a thread that the second one finds.
    used();
    let before = used();
    assert!(
        tokio::time::timeout(Duration::from_secs(30), statuses.next())
            .await
            .is_err()
    );
    let after = used();
    println!(
        "30 idle seconds: {} ms of processor time, {:.1} MB, {} threads",
        after.0 - before.0,
        after.1,
        after.2
    );
    // Starting PowerShell to look costs a little itself.
    assert!(after.0 - before.0 < 50.0);
}

struct NoTools;

impl vanish_core::sessions::mcp::McpSessions for NoTools {
    fn mcp_session<'a>(
        &'a self,
        _: &'a vanish_contracts::ThreadId,
    ) -> vanish_core::model::BoxFuture<'a, Option<vanish_core::sessions::mcp::McpSession>> {
        Box::pin(async { None })
    }
}

impl crate::adapters::ChatHost for NoTools {
    fn attachments_dir(&self) -> PathBuf {
        PathBuf::new()
    }
}

#[tokio::test]
async fn claude_code_mode_requires_an_explicit_account_choice() {
    let setup = Setup::new();
    let flag = "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE";
    for (value, sensitive, expected) in [
        ("1", false, Some("1")),
        ("0", false, Some("0")),
        ("1", true, None),
        ("other", false, None),
    ] {
        let providers = setup.start(&json!({"claudeAgent":{
            "driver":"claudeAgent","config":{"binaryPath":fake("claude")},
            "environment":[{"name":flag,"value":value,"sensitive":sensitive},
                {"name":"PRIVATE_VALUE","value":"example","sensitive":true}]
        }}));
        let account = providers.account(&id("claudeAgent")).unwrap();
        let chat = account.claude().unwrap().chat(None).unwrap();
        let env = chat.settings.get("env").and_then(Value::as_object);
        assert_eq!(env.and_then(|e| e.get(flag)?.as_str()), expected);
        assert!(env.is_none_or(|e| !e.contains_key("PRIVATE_VALUE")));
    }
}

#[tokio::test]
async fn cli_agents_are_opt_in_and_keep_the_choices_reported_by_the_program() {
    let setup = Setup::new();
    let providers = setup.start(&json!({}));
    for driver in ["devin", "grok"] {
        let snapshot = providers.snapshot(&id(driver)).unwrap();
        assert!(!snapshot.enabled && snapshot.status == State::Disabled);
        assert!(snapshot.models.is_empty());
        assert!(!snapshot.setup.as_ref().unwrap().can_authenticate);
    }
    let modes = |values: &[&str]| {
        values
            .iter()
            .map(|id| json!({"value":id}))
            .collect::<Vec<_>>()
    };
    for (driver, available, args, expected) in [
        (
            "devin",
            modes(&["ask", "accept-edits", "smart", "plan", "bypass"]),
            vec!["acp", "--process-model", "in-process"],
            json!([
                "approval-required",
                "auto-accept-edits",
                "auto",
                "full-access"
            ]),
        ),
        (
            "grok",
            modes(&[]),
            vec!["--no-auto-update", "agent", "stdio"],
            json!(["approval-required"]),
        ),
    ] {
        let program = setup.path(&format!(
            "a {driver} program{}",
            std::env::consts::EXE_SUFFIX
        ));
        crate::process::write_empty_program(&program);
        let providers = setup.start(
            &json!({(driver):{"driver":driver,"enabled":true,"config":{"binaryPath":program}}}),
        );
        let account = providers.account(&id(driver)).unwrap();
        let cli = account.cli().unwrap();
        let launch = cli.launch().unwrap();
        assert_eq!(launch.program, program);
        assert_eq!(launch.args, args);
        assert!(launch.auth_method.is_none());
        let mut info = vanish_acp::SessionInfo {
            config_options: json!([
                {"type":"select","id":"mode","category":"mode","currentValue":"accept-edits","options":available},
                {"type":"select","id":"model","category":"model","currentValue":"oak","options":[
                    {"group":"models","options":[{"value":"oak","name":"Oak"},{"value":"elm","name":"Elm"}]}]},
                {"type":"select","id":"thinking","category":"thinking","currentValue":"high","options":[
                    {"value":"off"},{"value":"high"},{"value":"high"}]},
                {"type":"boolean","id":"fast","currentValue":true},
                {"type":"select","id":"thinking","options":[{"value":"stale"}]},
            ]),
            ..vanish_acp::SessionInfo::default()
        };
        let mut first = providers.snapshot(account.id()).unwrap();
        cli.learn(&mut first, &info, None);
        let view = json!(&first);
        assert_eq!(view["supportedRuntimeModes"], expected);
        assert_eq!(view["showInteractionModeToggle"], driver == "devin");
        assert_eq!(first.models.len(), 2);
        let choices = &view["models"][0]["capabilities"]["optionDescriptors"];
        assert_eq!(choices.as_array().unwrap().len(), 2);
        assert_eq!(choices[0]["role"], "reasoning");
        assert_eq!(choices[0]["options"].as_array().unwrap().len(), 2);
        assert_eq!(choices[0]["currentValue"], "high");
        assert_eq!(choices[1]["currentValue"], true);
        assert_eq!(first.auth.status, Auth::Unknown);
        let mut chat = first.clone();
        let cwd = setup.path("project with spaces");
        info.commands = json!([{"name":"explain"},{"name":"explain"},{"name":"$ship"},{"name":"review","_meta":{"cognition.ai/category":"Skills"}}]);
        info.config_options[2]["currentValue"] = json!("off");
        info.config_options[3]["currentValue"] = json!(false);
        cli.learn(&mut chat, &info, Some(&cwd));
        assert_eq!(chat.models[0].capabilities, first.models[0].capabilities);
        let workspace = &chat.workspace_snapshots.as_ref().unwrap()[0];
        assert_eq!(
            workspace.slash_commands.len(),
            if driver == "devin" { 1 } else { 2 }
        );
        assert_eq!(
            workspace.skills.len(),
            if driver == "devin" { 2 } else { 1 }
        );
        assert_eq!(workspace.skills[0].name, "ship");
        assert!(chat.slash_commands.is_empty());
        let workspace = chat.workspace_snapshots.clone();
        info.config_options[1]["currentValue"] = json!("elm");
        cli.learn(&mut chat, &info, Some(&cwd));
        assert_eq!(chat.models[0].is_default, Some(true));
        assert_eq!(chat.models[1].is_default, None);
        assert_eq!(chat.workspace_snapshots, workspace);
        info.config_options.as_array_mut().unwrap().truncate(2);
        cli.learn(&mut chat, &info, Some(&cwd));
        let updated = crate::snapshot::merge(Some(&first), chat);
        assert_eq!(
            json!(updated.models[1])["capabilities"]["optionDescriptors"],
            json!([])
        );
        let mut signed_out = updated.clone();
        cli.signed_out(&mut signed_out);
        let cleared = crate::snapshot::merge(Some(&updated), signed_out);
        assert_eq!(cleared.auth.status, Auth::Unauthenticated);
        assert!(cleared.models.is_empty());
        assert!(cleared.workspace_snapshots.unwrap().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_run_on_the_accounts_of_the_settings() {
    let setup = Setup::new();
    let claude = json!({ "driver": "claudeAgent", "config": { "binaryPath": fake("claude") } });
    let providers = setup
        .start(&json!({ "codex": codex(), "claudeAgent": claude, "antigravity": antigravity() }));
    let db = vanish_db::Database::open(setup.path("test.sqlite")).unwrap();
    let clock = Arc::new(vanish_core::testing::FixedClock(crate::snapshot::clock()));
    let env = vanish_core::Env {
        store: vanish_core::store::Store::open(db).await.unwrap(),
        ids: Arc::new(vanish_core::ids::RandomIds::new(clock.clone())),
        clock,
        settings: Arc::new(vanish_core::testing::FixedSettings(Arc::default())),
    };
    let sessions = vanish_core::sessions::Sessions::new(env.clone(), Arc::default(), Vec::new());
    let task = providers.serve_chats(&sessions, env, Arc::new(NoTools));
    let mut keys = Vec::new();
    for name in ["codex", "claudeAgent", "antigravity"] {
        let adapter = sessions.adapter(&id(name)).unwrap();
        assert!(adapter.enabled() && adapter.driver().as_str() == name);
        keys.push(adapter.continuation_key().unwrap());
    }
    // A user can install the program after the server starts.
    for name in ["devin", "grok"] {
        let adapter = sessions.adapter(&id(name)).unwrap();
        assert!(!adapter.enabled());
        assert_eq!(adapter.driver().as_str(), name);
        let capabilities = adapter.capabilities();
        assert!(!capabilities.turns.supports_active_steering);
        assert!(!capabilities.threads.can_rollback_thread);
    }
    assert_eq!(keys[2], "antigravity:instance:antigravity");
    // The home of the account's environment, not the one of whoever runs the server.
    let own = setup.folder.path().file_name().unwrap().to_str().unwrap();
    assert!(keys[1].contains(own), "{}", keys[1]);

    let mut other = codex();
    std::fs::create_dir(setup.path("other")).unwrap();
    other["config"]["homePath"] = json!(setup.path("other").display().to_string());
    providers.apply_settings(&settings(
        &json!({ "codex": { "driver": "codex", "enabled": false }, "codex_other": other }),
    ));
    let added = async {
        while sessions.adapter(&id("codex_other")).is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(LONG, added).await.unwrap();
    assert!(!sessions.adapter(&id("codex")).unwrap().enabled());
    assert_ne!(
        sessions
            .adapter(&id("codex_other"))
            .unwrap()
            .continuation_key()
            .unwrap(),
        keys[0]
    );
    assert!(
        !providers
            .has_working_sessions(&[id("codex_other")], LONG)
            .await
    );

    // Off, Antigravity has no folder to start in; turned on, chats run on it without a restart.
    assert!(sessions.adapter(&id("antigravity")).is_none());
    providers.apply_settings(&settings(&json!({ "antigravity": antigravity() })));
    let turned_on = async {
        while sessions.adapter(&id("antigravity")).is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(LONG, turned_on).await.unwrap();
    task.abort();
}

/// Whether nobody works, one answer per question and then always yes.
#[derive(Default)]
struct Answers(Mutex<Vec<bool>>);

impl Quiet for Answers {
    fn quiet<'a>(&'a self) -> Pin<Box<dyn Future<Output = Option<Held>> + Send + 'a>> {
        let mut answers = lock(&self.0);
        let is_quiet = answers.is_empty() || answers.remove(0);
        Box::pin(async move { is_quiet.then(|| Box::new(()) as Held) })
    }
}

/// A codex as npm or OpenAI's installer puts it there, with a fake npm beside it.
struct Installed {
    setup: Setup,
    providers: Providers,
    quiet: Arc<Answers>,
    updates: AutoUpdates,
}

impl Installed {
    async fn new(by_npm: bool) -> Self {
        let mut setup = Setup::new();
        let (folder, name) = match (by_npm, cfg!(windows)) {
            (true, true) => ("npm", "codex.cmd"),
            (true, false) => ("npm/lib/node_modules/@openai/codex/bin", "codex"),
            (false, true) => ("home/.codex/packages/standalone/1/bin", "codex.cmd"),
            (false, false) => ("home/.codex/packages/standalone/1/bin", "codex"),
        };
        let folder = setup.path(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join(name);
        let script = tests_folder().join("fake/codex.mjs").display().to_string();
        let text = if cfg!(windows) {
            format!("@node \"{script}\" %*\r\n")
        } else {
            format!("#!/bin/sh\nexec node '{script}' \"$@\"\n")
        };
        std::fs::write(&program, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        if by_npm && cfg!(windows) {
            let package = folder.join("node_modules/@openai/codex");
            std::fs::create_dir_all(&package).unwrap();
            std::fs::write(package.join("package.json"), "{}").unwrap();
        }
        let fakes = tests_folder().join("fake/bin");
        let path = std::iter::once(fakes)
            .chain(std::env::split_paths(&setup.options.env["PATH"]))
            .collect::<Vec<_>>();
        let path = std::env::join_paths(path).unwrap().into_string().unwrap();
        setup.options.env.insert("PATH".to_owned(), path);
        let npm = setup.path("npm.json").display().to_string();
        setup.options.env.insert("FAKE_NPM".to_owned(), npm);
        let user = json!({ "type": "chatgpt", "email": "a@example.invalid", "planType": "plus" });
        std::fs::write(setup.path("signed-in"), user.to_string()).unwrap();
        let account = json!({ "driver": "codex", "config": { "binaryPath": program } });
        let providers = setup.start(&json!({ "codex": account }));
        let quiet = Arc::new(Answers::default());
        let updates =
            AutoUpdates::new(providers.clone(), setup.path("waiting.json"), quiet.clone());
        let installed = Self {
            setup,
            providers,
            quiet,
            updates,
        };
        installed.publish("0.180.0", false);
        installed.providers.check_new();
        until(&installed.providers, "codex", |provider| {
            provider.status == State::Ready && provider.version_advisory.is_some()
        })
        .await;
        installed
    }

    fn publish(&self, latest: &str, fails: bool) {
        let text = json!({ "latest": latest, "fails": fails }).to_string();
        std::fs::write(self.setup.path("npm.json"), text).unwrap();
    }

    /// A look for updates, so many hours after the first.
    async fn look(&self, hours: u64) {
        let start = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        self.updates
            .run(start + Duration::from_secs(hours * 60 * 60))
            .await;
    }

    fn count(&self, start: &str) -> usize {
        let log = self.setup.log();
        log.lines().filter(|line| line.starts_with(start)).count()
    }

    fn installations(&self) -> usize {
        self.count("npm install") + self.count("start update")
    }

    fn shown(&self) -> (Option<String>, Option<Update>) {
        let codex = self.providers.snapshot(&id("codex")).unwrap();
        (codex.version, codex.update_state.map(|state| state.status))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_release_is_installed_after_a_day_when_nobody_works() {
    for by_npm in [true, false] {
        let codex = Installed::new(by_npm).await;
        let old = Some("0.179.0".to_owned());
        assert_eq!(codex.shown(), (old.clone(), None));
        if !by_npm {
            assert_eq!(codex.count("npm"), 0, "nobody wants to know");
        }
        *lock(&codex.quiet.0) = vec![false];
        codex.look(0).await;
        assert!(!codex.setup.path("waiting.json").exists());
        codex.look(0).await;
        codex.look(23).await;
        assert_eq!(codex.installations(), 0);
        // An agent starts to work after the look began.
        *lock(&codex.quiet.0) = vec![true, false];
        codex.look(25).await;
        assert_eq!((codex.installations(), codex.shown()), (0, (old, None)));
        codex.look(25).await;
        let new = (Some("0.180.0".to_owned()), Some(Update::Succeeded));
        assert_eq!((codex.installations(), codex.shown()), (1, new));
        codex.look(100).await;
        assert_eq!(codex.installations(), 1);
        if !by_npm {
            codex.providers.refresh_account(&id("codex")).await;
            assert_eq!(codex.count("npm view"), 1, "asked again within hours");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_release_waits_its_own_day_and_a_failing_one_is_tried_twice() {
    let codex = Installed::new(true).await;
    codex.look(0).await;
    codex.publish("0.181.0", true);
    codex.look(25).await;
    codex.look(25).await;
    assert_eq!(codex.installations(), 0, "it is new");
    for (hours, installations) in [(50, 1), (60, 1), (75, 2), (500, 2)] {
        codex.look(hours).await;
        assert_eq!(codex.installations(), installations, "after {hours} hours");
    }
    let old = Some("0.179.0".to_owned());
    assert_eq!(codex.shown(), (old, Some(Update::Failed)));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_clock_asks_only_programs_that_can_have_something_new() {
    let setup = Setup::new();
    std::fs::write(
        setup.path("signed-in"),
        json!({ "type": "chatgpt", "email": "a@example.invalid", "planType": "plus" }).to_string(),
    )
    .unwrap();
    let claude = json!({ "driver": "claudeAgent", "config": { "binaryPath": fake("claude") } });
    let providers = setup.start(&json!({ "codex": codex(), "claudeAgent": claude }));
    providers.check_new();
    until(&providers, "codex", |codex| codex.status == State::Ready).await;
    until(&providers, "claudeAgent", |claude| {
        claude.status == State::Ready
    })
    .await;
    let before = setup.log();
    providers.check_on_time().await;
    let after = setup.log();
    let new: Vec<&str> = after[before.len()..].lines().collect();
    assert!(
        !new.is_empty() && new.iter().all(|line| line.contains("claude")),
        "{new:?}"
    );

    // One failure is not shown; two are.
    let good = std::fs::read(setup.path("claude.json")).unwrap();
    let bad = json!({ "version": { "code": 1, "stderr": "broken", "stdout": "" } }).to_string();
    let mut snapshots = providers.subscribe();
    for (comes_back, status) in [(true, State::Ready), (false, State::Error)] {
        std::fs::write(setup.path("claude.json"), &bad).unwrap();
        snapshots.borrow_and_update();
        let before = setup.log().len();
        let check = {
            let providers = providers.clone();
            tokio::spawn(async move { providers.check_on_time().await })
        };
        while setup.log().len() == before {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let shown = providers.snapshot(&id("claudeAgent")).unwrap();
        assert_eq!(shown.status, State::Ready, "shown at once");
        if comes_back {
            std::fs::write(setup.path("claude.json"), &good).unwrap();
        }
        check.await.unwrap();
        let shown = providers.snapshot(&id("claudeAgent")).unwrap();
        assert_eq!(shown.status, status);
    }
}
