//! Storage: cleanup of what is no longer used, and the size of the database.

use std::sync::Arc;

use vanish_contracts::{
    DatabaseReclaimError, Empty, Never, ServerSettingsError, ServerSettingsOperation,
    StorageCleanupReport, methods as m,
};

use crate::rpc::{End, Out};
use crate::server::Server;

pub(super) async fn clean(
    server: Arc<Server>,
    _: Empty,
) -> Result<StorageCleanupReport, ServerSettingsError> {
    // A removal is not left half done when the window closes.
    let sweep = tokio::spawn(async move {
        let swept = server.cleanup.run_now().await;
        let report = swept.map_err(|detail| ServerSettingsError {
            tag: Default::default(),
            settings_path: server.paths.settings_path.to_string_lossy().into_owned(),
            operation: ServerSettingsOperation::ReadFile,
            provider_instance_id: None,
            environment_variable: None,
            managed_setting: None,
            managed_by: None,
            provider_label: None,
            cause: Some(detail.into()),
        })?;
        Ok(StorageCleanupReport::clone(&report))
    });
    crate::rpc::joined(sweep).await
}

pub(super) async fn reports(
    server: Arc<Server>,
    _: Empty,
    mut out: Out<m::ServerGetStorageCleanupReport>,
) -> Result<(), End<Never>> {
    let mut reports = server.cleanup.reports();
    loop {
        let report = reports.borrow_and_update().clone();
        out.send(&report.as_deref().cloned()).await?;
        if reports.changed().await.is_err() {
            return Ok(());
        }
    }
}

pub(super) async fn database(
    server: Arc<Server>,
    _: Empty,
    mut out: Out<m::ServerGetDatabaseStorage>,
) -> Result<(), End<Never>> {
    server.database.measure().await;
    let mut sizes = server.database.subscribe();
    loop {
        let status = sizes.borrow_and_update().clone();
        out.send(&status).await?;
        if sizes.changed().await.is_err() {
            return Ok(());
        }
    }
}

pub(super) async fn reclaim(server: Arc<Server>, _: Empty) -> Result<(), DatabaseReclaimError> {
    server
        .database
        .reclaim(&server.stop)
        .await
        .map_err(|error| DatabaseReclaimError {
            tag: Default::default(),
            reason: format!("Could not give the space back: {error}"),
        })
}
