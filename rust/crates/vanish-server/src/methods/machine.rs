//! The computer: editors, processes, its load, and the local web servers on it.

use std::sync::Arc;

use vanish_contracts::{
    DiscoveredLocalServerList, Empty, HostResourcesSnapshot, LaunchEditorInput, Never,
    PreviewStopLocalServerError, PreviewStopLocalServerInput, ResourceTelemetryHistory,
    ResourceTelemetryHistoryInput, ResourceTelemetryRetryResult, ServerProcessDiagnosticsResult,
    ServerProcessResourceHistoryInput, ServerProcessResourceHistoryResult, ServerSignalProcessInput,
    ServerSignalProcessResult, ShellOpenInEditorError, SubscribeDiscoveredLocalServersInput,
    methods as m,
};
use vanish_machine::{Editors, HostResources, LocalServers, Processes};

use crate::rpc::{End, Out};
use crate::server::Server;

/// Each reads the computer only while somebody asks or watches.
pub(crate) struct Machine {
    pub(crate) editors: Editors,
    pub(crate) resources: HostResources,
    pub(crate) processes: Processes,
    pub(crate) local_servers: LocalServers,
}

pub(super) async fn open_in_editor(
    server: Arc<Server>,
    input: LaunchEditorInput,
) -> Result<(), ShellOpenInEditorError> {
    server.machine.editors.open(input).await
}

pub(super) async fn resources(
    server: Arc<Server>,
    _: Empty,
) -> Result<HostResourcesSnapshot, Never> {
    Ok(server.machine.resources.read().await)
}

pub(super) async fn diagnostics(
    server: Arc<Server>,
    _: Empty,
) -> Result<ServerProcessDiagnosticsResult, Never> {
    Ok(server.machine.processes.diagnostics().await)
}

pub(super) async fn signal(
    server: Arc<Server>,
    input: ServerSignalProcessInput,
) -> Result<ServerSignalProcessResult, Never> {
    Ok(server.machine.processes.signal(input).await)
}

pub(super) async fn process_history(
    server: Arc<Server>,
    input: ServerProcessResourceHistoryInput,
) -> Result<ServerProcessResourceHistoryResult, Never> {
    Ok(server.machine.processes.process_history(&input))
}

pub(super) async fn history(
    server: Arc<Server>,
    input: ResourceTelemetryHistoryInput,
) -> Result<ResourceTelemetryHistory, Never> {
    Ok(server.machine.processes.history(&input))
}

pub(super) async fn retry(
    server: Arc<Server>,
    _: Empty,
) -> Result<ResourceTelemetryRetryResult, Never> {
    Ok(server.machine.processes.retry().await)
}

pub(super) async fn watch_processes(
    server: Arc<Server>,
    _: Empty,
    mut out: Out<m::SubscribeResourceTelemetry>,
) -> Result<(), End<Never>> {
    let mut readings = server.machine.processes.watch();
    while let Some(reading) = readings.next().await {
        out.send(&*reading).await?;
    }
    Ok(())
}

pub(super) async fn local_servers(
    server: Arc<Server>,
    input: SubscribeDiscoveredLocalServersInput,
    mut out: Out<m::SubscribeDiscoveredLocalServers>,
) -> Result<(), End<Never>> {
    let configured = input.configured_urls.unwrap_or_default();
    let mut lists = server.machine.local_servers.watch(&configured);
    while let Some(list) = lists.next().await {
        let list: DiscoveredLocalServerList = list;
        out.send(&list).await?;
    }
    Ok(())
}

pub(super) async fn stop_local_server(
    server: Arc<Server>,
    input: PreviewStopLocalServerInput,
) -> Result<(), PreviewStopLocalServerError> {
    server.machine.local_servers.stop(input).await
}
