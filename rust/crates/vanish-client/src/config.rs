//! Server config and settings, kept current from the config stream.

use std::rc::Rc;
use std::sync::Arc;

use vanish_contracts::{
    DateTimeUtc, EnvironmentId, ExecutionEnvironmentDescriptor, ServerConfigStreamEvent as Event,
};
use vanish_rpc::Json;

use crate::composer::keep_folders;
use crate::core::Core;
use crate::{Failure, FailureReason, ServerConfig, ServerKey, ServerTarget, time};

/// Older servers need `hostPressure` for alerts. New ones also see the gauge in activity reports.
pub(crate) fn subscription_input() -> serde_json::Value {
    serde_json::json!({
        "agentSessions": true,
        "workspaceSnapshotsOnDemand": true,
        "hostPressure": true,
        "hostPressureOnDemand": true,
    })
}

fn decode(events: &[Json]) -> Option<Vec<Event>> {
    events
        .iter()
        .map(|event| vanish_contracts::json::from_str(event.get()).ok())
        .collect()
}

fn check(expected: Option<&str>, actual: &EnvironmentId) -> Result<(), Failure> {
    if let Some(expected) = expected
        && actual.as_str() != expected
    {
        let mut failure = Failure::new(
            FailureReason::Configuration,
            format!(
                "This address now runs a different Vanish server ({actual}, previously {expected}). \
                 Reconnect to the original server to send any waiting changes. \
                 Review the connection in Settings to use a different server."
            ),
        );
        failure.replacement = Some(actual.to_string());
        return Err(failure);
    }
    Ok(())
}

/// No list, chat, notification or command may use this socket until the saved key is bound.
pub(crate) async fn confirm(
    core: &Rc<Core>,
    key: &ServerKey,
    target: &ServerTarget,
    actual: &EnvironmentId,
) -> Result<(), Failure> {
    check(target.environment_id.as_deref(), actual)?;
    let replaced = || Failure::new(FailureReason::Transport, "The connection changed.");
    let generation = core.with(|state| {
        let server = state.servers.get_mut(key).ok_or_else(replaced)?;
        if !server.target.same_route(target) {
            return Err(replaced());
        }
        check(server.target.environment_id.as_deref(), actual)?;
        if let Some(why) = &server.later_error {
            let mut failure = Failure::new(
                FailureReason::Configuration,
                format!("Could not restore offline changes. {why}"),
            );
            // There is no remove-and-add action for this computer. An unidentified
            // old journal must stay on the original key, even after an explicit choice.
            if target.this_machine && target.environment_id.is_none() && server.bound.is_none() {
                failure.replacement = Some(actual.to_string());
            }
            return Err(failure);
        }
        check(server.bound.as_ref().map(|id| id.as_str()), actual)?;
        if server.bound.is_none() {
            server.bound = Some(actual.clone());
            server.later_dirty = core.settings.state_dir.is_some();
        }
        Ok(server.list_unsaved.clone())
    })?;
    crate::later::save(core, key)
        .await
        .map_err(|why| Failure::new(FailureReason::Configuration, why.to_string()))?;
    core.with(|state| {
        let server = state.servers.get(key).ok_or_else(replaced)?;
        if !Rc::ptr_eq(&server.list_unsaved, &generation) || !server.target.same_route(target) {
            return Err(replaced());
        }
        check(server.target.environment_id.as_deref(), actual)
    })
}

fn check_snapshots(events: &[Event], expected: &EnvironmentId) -> Result<(), Failure> {
    for event in events {
        if let Event::Snapshot(snapshot) = event {
            check(
                Some(expected.as_str()),
                &snapshot.config.environment.environment_id,
            )?;
        }
    }
    Ok(())
}

/// Takes the first events of a session, which carry the whole config.
pub(crate) async fn first(
    core: &Rc<Core>,
    key: &ServerKey,
    target: &ServerTarget,
    asked: DateTimeUtc,
    events: &[Json],
) -> Result<ExecutionEnvironmentDescriptor, Failure> {
    let label = &target.label;
    let incompatible = || {
        Failure::new(
            FailureReason::Unsupported,
            format!(
                "{label} sent an incompatible server configuration. \
                 Update the client and server to compatible versions."
            ),
        )
    };
    let events = decode(events).ok_or_else(incompatible)?;
    let environment = events
        .iter()
        .find_map(|event| match event {
            Event::Snapshot(snapshot) => Some(snapshot.config.environment.clone()),
            _ => None,
        })
        .ok_or_else(incompatible)?;
    check_snapshots(&events, &environment.environment_id)?;
    let read_at = events.iter().find_map(|event| match event {
        Event::Snapshot(snapshot) => snapshot.config.server_time.as_deref()?.parse().ok(),
        _ => None,
    });
    let ahead = read_at.map_or(0, |at| ahead(at, asked, time::now()));
    confirm(core, key, target, &environment.environment_id).await?;
    core.with(|state| {
        if let Some((server, changes)) = state.server(key)
            && server.clock_ahead != ahead
        {
            server.clock_ahead = ahead;
            changes.config = true;
        }
    });
    store(core, key, events);
    Ok(environment)
}

/// How far a clock is ahead that was read between a question and its answer. The least that explains
/// it: a clock that agrees is not moved by the time the answer took.
fn ahead(read_at: DateTimeUtc, asked: DateTimeUtc, answered: DateTimeUtc) -> i64 {
    let [read_at, asked, answered] = [read_at, asked, answered].map(|at| at.epoch_millis());
    read_at - read_at.clamp(asked, answered.max(asked))
}

/// Applies later events of a session.
pub(crate) fn apply(
    core: &Rc<Core>,
    key: &ServerKey,
    label: &str,
    events: &[Json],
) -> Result<(), Failure> {
    let events = decode(events).ok_or_else(|| {
        Failure::new(
            FailureReason::RemoteUnavailable,
            format!("{label} sent a server configuration update this client could not read."),
        )
    })?;
    core.with(|state| {
        state
            .servers
            .get(key)
            .and_then(|server| server.bound.as_ref())
            .map_or(Ok(()), |expected| check_snapshots(&events, expected))
    })?;
    store(core, key, events);
    Ok(())
}

fn store(core: &Rc<Core>, key: &ServerKey, events: Vec<Event>) {
    let release = core.with(|state| {
        let Some((server, changes)) = state.server(key) else {
            return false;
        };
        let was = crate::cache::under_pressure(server);
        for event in events {
            if let Event::AgentSessionsUpdated(update) = event {
                let sessions = &mut server.shell.view.agent_sessions;
                if sessions.as_deref() != Some(&update.payload) {
                    *sessions = Some(Arc::new(update.payload));
                    changes.agent_sessions = true;
                }
                continue;
            }
            let persistent = !matches!(event, Event::HostPressureUpdated(_));
            if project(&mut server.config, event) {
                changes.config = true;
                if persistent && server.shell.held && core.settings.cache_dir.is_some() {
                    server.list_unsaved.notify_one();
                }
            }
        }
        !was && crate::cache::under_pressure(server)
    });
    if release {
        crate::cache::trim(core, true);
    }
}

/// These reports describe this connection alone. A cached chat cannot confirm either.
pub(crate) fn forget_live(core: &Core, key: &ServerKey) {
    core.with(|state| {
        let Some((server, changes)) = state.server(key) else {
            return;
        };
        if server.shell.view.agent_sessions.take().is_some() {
            changes.agent_sessions = true;
        }
        if let Some(config) = &mut server.config
            && config.host_pressure.is_some()
        {
            Arc::make_mut(config).host_pressure = None;
            changes.config = true;
        }
    });
}

/// Applies one event; returns whether anything differs.
pub(crate) fn project(config: &mut Option<Arc<ServerConfig>>, event: Event) -> bool {
    if let Event::Snapshot(snapshot) = event {
        let mut next = snapshot.config;
        // Pressure has its own events; a snapshot lacks it.
        if let Some(held) = config.as_deref() {
            keep_folders(held, &mut next);
            next.host_pressure = next.host_pressure.or_else(|| held.host_pressure.clone());
            if *held == next {
                return false;
            }
        }
        *config = Some(Arc::new(next));
        return true;
    }
    let Some(held) = config else {
        return false;
    };
    if let Event::HostPressureUpdated(update) = event {
        if held.host_pressure.as_ref() == Some(&update.payload) {
            return false;
        }
        Arc::make_mut(held).host_pressure = Some(update.payload);
        return true;
    }
    let mut next = ServerConfig::clone(held);
    match event {
        Event::KeybindingsUpdated(event) => {
            next.keybindings = event.payload.keybindings;
            next.issues = event.payload.issues;
        }
        Event::ProviderStatuses(event) => {
            next.providers = event.payload.providers;
            keep_folders(held, &mut next);
        }
        Event::SettingsUpdated(event) => {
            next.settings = event.payload.settings;
            next.settings_file_failure = event.payload.settings_file_failure;
        }
        // Taken above.
        Event::Snapshot(_) | Event::HostPressureUpdated(_) | Event::AgentSessionsUpdated(_) => {
            return false;
        }
    }
    if **held == next {
        return false;
    }
    *held = Arc::new(next);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_pressure_report_neither_wakes_the_ui_nor_replaces_the_snapshot() {
        let initial: ServerConfig =
            vanish_contracts::json::from_str(include_str!("../tests/fixtures/server-config.json"))
                .unwrap();
        let mut config = Some(Arc::new(initial));
        let report = |level: &str| {
            serde_json::from_value(serde_json::json!({
                "version": 1, "type": "hostPressureUpdated", "payload": {
                    "memory": level, "disk": "none", "cpu": "none", "io": "none",
                    "diskFreeBytes": null, "heaviestAgents": [],
                }
            }))
            .unwrap()
        };
        assert!(project(&mut config, report("severe")));
        let previous = config.as_ref().unwrap().clone();
        assert!(!project(&mut config, report("severe")));
        assert!(Arc::ptr_eq(&previous, config.as_ref().unwrap()));
        assert!(project(&mut config, report("none")));
    }

    #[test]
    fn a_clock_is_only_ahead_by_what_the_answer_cannot_explain() {
        let at = |millis| DateTimeUtc::from_epoch_millis(millis).unwrap();
        let ahead = |read_at| ahead(at(read_at), at(1_000), at(1_400));
        assert_eq!(ahead(1_200), 0);
        assert_eq!(ahead(61_400), 60_000);
        assert_eq!(ahead(400), -600);
    }
}
