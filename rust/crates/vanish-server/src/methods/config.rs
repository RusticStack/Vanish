//! The server's config, settings and shortcuts, and the streams that keep a client up to date.

use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast;
use vanish_contracts::{
    Empty, KeybindingsConfigError, Never, ServerGetConfigError, ServerProvider,
    ServerRemoveKeybindingInput, ServerRemoveKeybindingResult, ServerSettings, ServerSettingsError,
    ServerSettingsOperation, ServerSettingsPatch, ServerUpdateSettingsInput,
    ServerUpsertKeybindingInput, SubscribeServerConfigInput, lit, methods as m,
};
use vanish_machine::InstalledEditors;
use vanish_providers::view::ConfigView;
use vanish_settings::keybindings::{ConfigState, rules};
use vanish_settings::ownership::iso_now;

use crate::lifecycle;
use crate::rpc::{End, Out, blocking};
use crate::server::Server;

const ASK_AGAIN: Duration = Duration::from_secs(10);
const SSH_PORT: u16 = 22;
/// The server asks itself, so silence means that nobody listens.
const SSH_ANSWERS_WITHIN: Duration = Duration::from_millis(300);

pub(super) async fn probe(_: Arc<Server>, _: Empty) -> Result<Value, Never> {
    Ok(json!({ "serverTime": iso_now() }))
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
    installed: &InstalledEditors,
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
    let home = server.environment.home.to_string_lossy();
    let mut config = json!({
        "environment": server.environment.descriptor(),
        "cwd": home,
        "hostname": server.environment.hostname,
        "homeDirectory": home,
        "keybindingsConfigPath": server.paths.keybindings_path.to_string_lossy(),
        "keybindings": keybindings.keybindings,
        "issues": keybindings.issues,
        "providers": providers,
        "availableEditors": installed.editors,
        "observability": {
            "logsDirectoryPath": server.paths.logs_dir.to_string_lossy(),
            "localTracingEnabled": true,
            "otlpTracesEnabled": false,
            "otlpMetricsEnabled": false,
        },
        "settings": settings,
        "shellResumeCompletionMarker": true,
        "shellThreadFamilies": true,
        "threadLinkMetadata": true,
        "shellOlderSettled": true,
        "threadResumeCompletionMarker": true,
        "threadSnapshotPagination": true,
        "threadFind": true,
        "threadFindProgressive": true,
        "secretProviderSettings": true,
        "secretReferences": true,
        "secretRequestReferences": true,
        "pastedSecretFiles": true,
        "pastedSecretReferences": true,
        "serverTime": iso_now(),
    });
    if let Some(failure) = settings_file_failure(server) {
        config["settingsFileFailure"] = failure;
    }
    let folders = server.workspaces.folders();
    config["newProjectsRoot"] = folders.named_projects_root().into();
    if let Some(root) = folders.scratch_root() {
        config["scratchWorkspaceRoot"] = root.into();
    }
    let on_tailnet = server.on_tailnet.get();
    if let Some((on_tailnet, address)) = on_tailnet.and_then(|own| Some((own, own.address()?))) {
        config["directEndpoints"] =
            json!([{ "kind": "tailnet", "httpBaseUrl": format!("http://{address}/") }]);
        // An editor on another computer opens files here through SSH.
        let ssh = (address.ip(), SSH_PORT).into();
        if let Some(name) = on_tailnet.name()
            && TcpStream::connect_timeout(&ssh, SSH_ANSWERS_WITHIN).is_ok()
        {
            let mut target = json!({ "kind": "tailscale", "host": name });
            if let Ok(user) = std::env::var("USERNAME").or_else(|_| std::env::var("USER")) {
                target["username"] = user.into();
            }
            config["remoteOpenTargets"] = json!([target]);
        }
    }
    if let Some(kind) = installed.reveal_kind {
        config["shellRevealInFileManager"] = true.into();
        config["shellRevealInFileManagerKind"] = json!(kind);
    }
    if vanish_contracts::LEGACY_CLIENT {
        config["auth"] = json!({
            "policy": "loopback-browser",
            "bootstrapMethods": ["one-time-token"],
            "sessionMethods": ["browser-session-cookie", "bearer-access-token"],
            "sessionCookieName": "vanish_session",
        });
    }
    Ok(config)
}

pub(super) async fn get(server: Arc<Server>, _: Empty) -> Result<Value, ServerGetConfigError> {
    let installed = server.machine.editors.installed().await;
    blocking(move || {
        let statuses = server.providers.statuses(ConfigView::default());
        load(&server, false, &installed, statuses.first())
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
) -> Result<Value, End<ServerGetConfigError>> {
    let installed = server.machine.editors.installed().await;
    let (server, providers) = (Arc::clone(server), providers.to_vec());
    blocking(move || {
        let config = load(&server, omit_keybindings, &installed, &providers)?;
        Ok(json!({ "version": 1, "type": "snapshot", "config": config }))
    })
    .await
    .map_err(End::Failed)
}

/// Resolves when Git, which was too slow for the snapshot, has said whether chats may live
/// outside a project.
async fn scratch_answered(server: &Arc<Server>) {
    if server.workspaces.folders().is_scratch_known() {
        return std::future::pending().await;
    }
    loop {
        tokio::time::sleep(ASK_AGAIN).await;
        let folders = Arc::clone(server.workspaces.folders());
        if blocking(move || folders.scratch_root().is_some() || folders.is_scratch_known()).await {
            return;
        }
    }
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
    let providers = statuses.first().to_vec();
    let mut pressure =
        (input.host_pressure == Some(true)).then(|| server.machine.resources.watch_pressure());
    let installed = server.machine.editors.installed().await;
    let mut on_tailnet = server.on_tailnet.get().cloned();
    let known = input.known_config_digest;
    let first = blocking({
        let server = Arc::clone(&server);
        move || {
            let config = load(&server, omit_keybindings, &installed, &providers)?;
            let unchanged = known.and_then(|known| {
                let typed: vanish_contracts::ServerConfig =
                    serde_json::from_value(config.clone()).ok()?;
                (typed.snapshot_digest().ok()? == known).then(|| typed.snapshot_unchanged())
            });
            Ok::<_, ServerGetConfigError>(match unchanged {
                Some(event) => json!(event),
                None => json!({ "version": 1, "type": "snapshot", "config": config }),
            })
        }
    })
    .await
    .map_err(End::Failed)?;
    out.send(&first).await?;

    let mut label = server.environment.label();
    let mut late_scratch = std::pin::pin!(scratch_answered(&server));
    let mut is_scratch_late = true;
    loop {
        let event = tokio::select! {
            Some(_) = newest(&mut settings_changes) => {
                let now = server.environment.label();
                // Clients read the name of the computer from snapshots.
                if std::mem::replace(&mut label, now.clone()) == now {
                    settings_updated(&server).await?
                } else {
                    snapshot(&server, omit_keybindings, statuses.first()).await?
                }
            }
            () = &mut late_scratch, if is_scratch_late => {
                is_scratch_late = false;
                snapshot(&server, omit_keybindings, statuses.first()).await?
            }
            Some(()) = async { on_tailnet.as_mut()?.changed().await } => {
                snapshot(&server, omit_keybindings, statuses.first()).await?
            }
            Ok(()) = file_failure.changed() => settings_updated(&server).await?,
            Some(state) = newest(&mut keybindings_changes), if !omit_keybindings => json!({
                "version": 1,
                "type": "keybindingsUpdated",
                "payload": { "keybindings": state.keybindings, "issues": state.issues },
            }),
            Some(event) = statuses.next() => event,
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

pub(super) async fn lifecycle(
    server: Arc<Server>,
    _: Empty,
    mut out: Out<m::SubscribeServerLifecycle>,
) -> Result<(), End<Never>> {
    let mut events = server.lifecycle.subscribe();
    let mut sent = 0;
    loop {
        let new = lifecycle::after(&events.borrow_and_update(), sent);
        for event in &new {
            sent = event["sequence"].as_u64().unwrap_or(sent);
            out.send(event).await?;
        }
        if events.changed().await.is_err() {
            return Ok(());
        }
    }
}

pub(super) async fn settings(
    server: Arc<Server>,
    _: Empty,
) -> Result<ServerSettings, ServerSettingsError> {
    blocking(move || {
        let settings = server.settings.get()?;
        server.settings.for_client(&settings)
    })
    .await
    .map_err(|error| *error)
}

pub(super) async fn update_settings(
    server: Arc<Server>,
    input: ServerUpdateSettingsInput,
) -> Result<ServerSettings, ServerSettingsError> {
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
                    environment_variable: None,
                    managed_setting: None,
                    managed_by: None,
                    provider_label: None,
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

/// Only the user's own shortcuts, for a client that has the same defaults.
fn keybindings_result(
    state: &ConfigState,
    overrides_only: Option<bool>,
    digest: Option<&str>,
) -> ServerRemoveKeybindingResult {
    let compact = overrides_only == Some(true) && digest == Some(rules::defaults_digest());
    ServerRemoveKeybindingResult {
        keybindings: if compact {
            rules::extract_overrides(&state.keybindings)
        } else {
            state.keybindings.clone()
        },
        issues: state.issues.clone(),
        overrides_only: compact.then_some(lit::True),
    }
}

pub(super) async fn upsert_keybinding(
    server: Arc<Server>,
    input: ServerUpsertKeybindingInput,
) -> Result<ServerRemoveKeybindingResult, KeybindingsConfigError> {
    blocking(move || {
        let state = server.keybindings.upsert(&input).map_err(|error| *error)?;
        let digest = input.keybindings_defaults_digest.as_deref();
        Ok(keybindings_result(&state, input.overrides_only, digest))
    })
    .await
}

pub(super) async fn remove_keybinding(
    server: Arc<Server>,
    input: ServerRemoveKeybindingInput,
) -> Result<ServerRemoveKeybindingResult, KeybindingsConfigError> {
    blocking(move || {
        let state = server.keybindings.remove(&input).map_err(|error| *error)?;
        let digest = input.keybindings_defaults_digest.as_deref();
        Ok(keybindings_result(&state, input.overrides_only, digest))
    })
    .await
}
