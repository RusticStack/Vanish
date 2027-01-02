//! The server's config, settings and shortcuts, and the streams that keep a client up to date.

mod probes;

use std::sync::Arc;

pub(crate) use probes::Probes;
use probes::{Answer, Tools};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use vanish_contracts::{
    Empty, KeybindingsConfigError, Never, ServerGetConfigError, ServerProvider,
    ServerRemoveKeybindingInput, ServerRemoveKeybindingResult, ServerSettings, ServerSettingsError,
    ServerSettingsOperation, ServerSettingsPatch, ServerUpdateSettingsInput,
    ServerUpsertKeybindingInput, SubscribeServerConfigInput, methods as m,
};
use vanish_providers::view::ConfigView;
use vanish_settings::keybindings::ConfigState;
use vanish_settings::ownership::iso_now;

use crate::rpc::{End, Out, blocking};
use crate::server::Server;

/// Changes of settings and shortcuts are written in the order they came: threads keep none.
static CHANGES: Mutex<()> = Mutex::const_new(());

pub(super) async fn probe(server: Arc<Server>, _: Empty) -> Result<Value, Never> {
    Ok(json!({ "serverTime": iso_now(), "environmentId": server.environment.id }))
}

/// Where the settings file is and why it is not in use, if it is not.
fn settings_file_failure(server: &Server) -> Option<Value> {
    let message = server.settings.file_failure().borrow().clone()?;
    let path = server.settings.path().to_string_lossy();
    Some(json!({ "path": path, "message": message }))
}

fn load(
    server: &Server,
    omit_keybindings: bool,
    tools: &Tools,
    providers: &[ServerProvider],
) -> Result<Value, ServerGetConfigError> {
    let keybindings = if omit_keybindings {
        Arc::new(ConfigState {
            keybindings: Vec::new(),
            issues: Vec::new(),
        })
    } else {
        server
            .keybindings
            .snapshot()
            .map_err(|error| ServerGetConfigError::KeybindingsConfigParseError(*error))?
    };
    let settings = server
        .settings
        .get()
        .and_then(|settings| server.settings.for_client(&settings))
        .map_err(ServerGetConfigError::ServerSettingsError)?;
    // An app of version 0.1.0 refuses a config without `cwd` and the three flags of `observability`.
    let mut config = json!({
        "environment": server.environment.descriptor(),
        "cwd": server.environment.home.to_string_lossy(),
        "keybindingsConfigPath": server.paths.keybindings_path.to_string_lossy(),
        "keybindings": keybindings.keybindings,
        "issues": keybindings.issues,
        "providers": providers,
        "availableEditors": tools.editors,
        "observability": {
            "logsDirectoryPath": server.paths.logs_dir.to_string_lossy(),
            "localTracingEnabled": true,
            "otlpTracesEnabled": false,
            "otlpMetricsEnabled": false,
        },
        "settings": settings,
        "serverTime": iso_now(),
    });
    if let Some(failure) = settings_file_failure(server) {
        config["settingsFileFailure"] = failure;
    }
    let folders = server.workspaces.folders();
    config["newProjectsRoot"] = folders.named_projects_root().into();
    if let Some(root) = &tools.scratch {
        config["scratchWorkspaceRoot"] = root.as_str().into();
    }
    let on_tailnet = server.on_tailnet.get();
    if let Some((on_tailnet, address)) = on_tailnet.and_then(|own| Some((own, own.address()?))) {
        config["directEndpoints"] =
            json!([{ "kind": "tailnet", "httpBaseUrl": format!("http://{address}/") }]);
        // An editor on another computer opens files here through SSH.
        if tools.ssh == Some(address.ip())
            && let Some(name) = on_tailnet.name()
        {
            let mut target = json!({ "kind": "tailscale", "host": name });
            if let Ok(user) = std::env::var("USERNAME").or_else(|_| std::env::var("USER")) {
                target["username"] = user.into();
            }
            config["remoteOpenTargets"] = json!([target]);
        }
    }
    Ok(config)
}

pub(super) async fn get(server: Arc<Server>, _: Empty) -> Result<Value, ServerGetConfigError> {
    let answer = probes::get(&server).await;
    blocking(move || {
        let statuses = server.providers.statuses(ConfigView::default());
        load(&server, false, &answer.tools, statuses.first())
    })
    .await
}

/// The newest value of a channel; missing some does not matter, because each holds the whole state.
async fn newest<T: Clone>(changes: &mut broadcast::Receiver<T>) -> Option<T> {
    loop {
        match changes.recv().await {
            Ok(value) => return Some(value),
            Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return None,
        }
    }
}

async fn settings_updated(server: &Arc<Server>) -> Result<Value, End<ServerGetConfigError>> {
    let server = Arc::clone(server);
    blocking(move || {
        let settings = server.settings.get()?;
        let mut payload = json!({ "settings": server.settings.for_client(&settings)? });
        if let Some(failure) = settings_file_failure(&server) {
            payload["settingsFileFailure"] = failure;
        }
        Ok(json!({ "version": 1, "type": "settingsUpdated", "payload": payload }))
    })
    .await
    .map_err(|error| End::Failed(ServerGetConfigError::ServerSettingsError(error)))
}

async fn snapshot(
    server: &Arc<Server>,
    omit_keybindings: bool,
    providers: &[ServerProvider],
    answer: Option<Arc<Answer>>,
) -> Result<Value, End<ServerGetConfigError>> {
    let (server, providers) = (Arc::clone(server), providers.to_vec());
    blocking(move || {
        let unknown = Tools::default();
        let tools = answer.as_ref().map_or(&unknown, |answer| &answer.tools);
        let config = load(&server, omit_keybindings, tools, &providers)?;
        Ok(json!({ "version": 1, "type": "snapshot", "config": config }))
    })
    .await
    .map_err(End::Failed)
}

pub(super) async fn subscribe(
    server: Arc<Server>,
    input: SubscribeServerConfigInput,
    mut out: Out<m::SubscribeServerConfig>,
) -> Result<(), End<ServerGetConfigError>> {
    let omit_keybindings = input.omit_keybindings == Some(true);
    // Before the snapshot, so that no change falls between the two.
    let mut settings_changes = server.settings.subscribe();
    let mut file_failure = server.settings.file_failure();
    let mut keybindings_changes = server.keybindings.subscribe();

    // Apps follow this only while they are in front, where the user may come back to from
    // installing a program.
    tokio::spawn({
        let providers = server.providers.clone();
        async move { providers.look_again(false).await }
    });
    let mut statuses = server.providers.statuses(ConfigView::from(&input));
    let mut sessions = (input.agent_sessions == Some(true)).then(|| {
        let mut sessions = server.core.sessions.attachments();
        sessions.mark_changed();
        sessions
    });
    let mut pressure = (input.host_pressure == Some(true)).then(|| {
        if input.host_pressure_on_demand == Some(true) {
            server.machine.resources.watch_alerts(
                server.background.working.subscribe(),
                server.background.gauge_until.subscribe(),
            )
        } else {
            server.machine.resources.watch_pressure()
        }
    });
    let mut on_tailnet = server.on_tailnet.get().cloned();
    let mut answer = probes::ready(&server);
    out.send(&snapshot(&server, omit_keybindings, statuses.first(), answer.clone()).await?)
        .await?;

    let mut label = server.environment.label();
    let mut late = std::pin::pin!(probes::next(&server, answer.clone()));
    loop {
        let event = tokio::select! {
            Some(_) = newest(&mut settings_changes) => {
                let now = server.environment.label();
                // Clients read the name of the computer from snapshots.
                if std::mem::replace(&mut label, now.clone()) == now {
                    settings_updated(&server).await?
                } else {
                    snapshot(&server, omit_keybindings, statuses.first(), answer.clone()).await?
                }
            }
            available = &mut late => {
                answer = Some(available);
                late.set(probes::next(&server, answer.clone()));
                snapshot(&server, omit_keybindings, statuses.first(), answer.clone()).await?
            }
            Some(()) = async { on_tailnet.as_mut()?.changed().await } => {
                answer = probes::ready(&server);
                late.set(probes::next(&server, answer.clone()));
                snapshot(&server, omit_keybindings, statuses.first(), answer.clone()).await?
            }
            Ok(()) = file_failure.changed() => settings_updated(&server).await?,
            Some(state) = newest(&mut keybindings_changes), if !omit_keybindings => json!({
                "version": 1,
                "type": "keybindingsUpdated",
                "payload": { "keybindings": state.keybindings, "issues": state.issues },
            }),
            Some(event) = statuses.next() => event,
            Some(payload) = async {
                let sessions = sessions.as_mut()?;
                sessions.changed().await.ok()?;
                Some(sessions.borrow_and_update().clone())
            } => json!({
                "version": 1,
                "type": "agentSessionsUpdated",
                "payload": payload,
            }),
            Some(payload) = async { pressure.as_mut()?.next().await } => json!({
                "version": 1,
                "type": "hostPressureUpdated",
                "payload": *payload,
            }),
            else => return Ok(()),
        };
        out.send(&event).await?;
    }
}

pub(super) async fn update_settings(
    server: Arc<Server>,
    input: ServerUpdateSettingsInput,
) -> Result<ServerSettings, ServerSettingsError> {
    let _turn = CHANGES.lock().await;
    blocking(move || {
        // The client's patch is the server's with less in it.
        let patch = serde_json::to_value(input.patch)
            .and_then(serde_json::from_value::<ServerSettingsPatch>)
            .map_err(|error| {
                Box::new(ServerSettingsError {
                    tag: Default::default(),
                    settings_path: server.settings.path().display().to_string(),
                    operation: ServerSettingsOperation::Normalize,
                    provider_instance_id: None,
                    cause: Some(error.to_string().into()),
                })
            })?;
        let settings = match &input.provider_instance_mutation {
            Some(mutation) => server.settings.update_provider_instance(mutation, &patch)?,
            None => server.settings.update(&patch)?,
        };
        server.settings.for_client(&settings)
    })
    .await
    .map_err(|error| *error)
}

fn keybindings_result(state: &ConfigState) -> ServerRemoveKeybindingResult {
    ServerRemoveKeybindingResult {
        keybindings: state.keybindings.clone(),
        issues: state.issues.clone(),
    }
}

pub(super) async fn upsert_keybinding(
    server: Arc<Server>,
    input: ServerUpsertKeybindingInput,
) -> Result<ServerRemoveKeybindingResult, KeybindingsConfigError> {
    let _turn = CHANGES.lock().await;
    blocking(move || {
        let state = server.keybindings.upsert(&input).map_err(|error| *error)?;
        Ok(keybindings_result(&state))
    })
    .await
}

pub(super) async fn remove_keybinding(
    server: Arc<Server>,
    input: ServerRemoveKeybindingInput,
) -> Result<ServerRemoveKeybindingResult, KeybindingsConfigError> {
    let _turn = CHANGES.lock().await;
    blocking(move || {
        let state = server.keybindings.remove(&input).map_err(|error| *error)?;
        Ok(keybindings_result(&state))
    })
    .await
}
