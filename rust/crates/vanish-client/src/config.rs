//! Server config and settings, kept current from the config stream.

use std::rc::Rc;
use std::sync::Arc;

use vanish_contracts::{
    DateTimeUtc, ExecutionEnvironmentDescriptor, ServerConfigStreamEvent as Event,
};
use vanish_rpc::Json;

use crate::composer::keep_folders;
use crate::core::Core;
use crate::{Failure, FailureReason, ServerConfig, ServerKey, ServerTarget, time};

/// Older servers need `hostPressure` for alerts. New ones also see the gauge in activity reports.
pub(crate) fn subscription_input() -> serde_json::Value {
    serde_json::json!({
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

/// Takes the first events of a session, which carry the whole config.
pub(crate) fn first(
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
    if let Some(expected) = &target.environment_id
        && environment.environment_id.as_str() != expected
    {
        return Err(Failure::new(
            FailureReason::Configuration,
            format!(
                "This address now runs a different Vanish server ({}, not {expected}). \
                 Remove this connection and add it again.",
                environment.environment_id.as_str()
            ),
        ));
    }
    let read_at = events.iter().find_map(|event| match event {
        Event::Snapshot(snapshot) => snapshot.config.server_time.as_deref()?.parse().ok(),
        _ => None,
    });
    let ahead = read_at.map_or(0, |at| ahead(at, asked, time::now()));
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
            if project(&mut server.config, event) {
                changes.config = true;
            }
        }
        !was && crate::cache::under_pressure(server)
    });
    if release {
        crate::cache::trim(core, true);
    }
}

/// Only a live subscription can tell us when to lift a restriction.
pub(crate) fn forget_pressure(core: &Core, key: &ServerKey) {
    core.with(|state| {
        if let Some(server) = state.servers.get_mut(key)
            && let Some(config) = &mut server.config
            && config.host_pressure.is_some()
        {
            Arc::make_mut(config).host_pressure = None;
            state.changes.server(key).config = true;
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
        Event::Snapshot(_) | Event::HostPressureUpdated(_) => return false,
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
