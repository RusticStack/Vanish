//! The tabs of the browser that agents and the user share.

use std::sync::Arc;

use tokio::sync::broadcast::error::RecvError;
use vanish_contracts::{
    Empty, Never, PreviewAdjustInput, PreviewClearProfileError, PreviewClearProfileInput,
    PreviewCloseInput, PreviewControlRequiredError, PreviewError, PreviewListInput,
    PreviewListResult, PreviewOpenInput, PreviewReportProfilesInput, PreviewReportStatusInput,
    PreviewResizeInput, PreviewSessionSnapshot, lit, methods as m,
};

use crate::rpc::{Connection, End, Out};
use crate::server::Server;

pub(super) async fn open(
    server: Arc<Server>,
    mut input: PreviewOpenInput,
) -> Result<PreviewSessionSnapshot, PreviewError> {
    // The app knows a file by its path here: how it reaches the server itself, through a tunnel
    // say, means nothing to a browser on this computer.
    if let Some(asset) = input
        .url
        .as_deref()
        .filter(|url| url.starts_with(vanish_http::ASSETS))
    {
        match server.own_address(asset).await {
            Ok(address) => input.url = Some(address),
            Err(error) => tracing::warn!(%error, "no address for the browser's files"),
        }
    }
    server.preview.open(input)
}

pub(super) async fn resize(
    server: Arc<Server>,
    input: PreviewResizeInput,
) -> Result<PreviewSessionSnapshot, PreviewError> {
    server.preview.resize(input)
}

pub(super) async fn adjust(
    server: Arc<Server>,
    input: PreviewAdjustInput,
) -> Result<PreviewSessionSnapshot, PreviewError> {
    server.preview.adjust(&input)
}

pub(super) async fn close(server: Arc<Server>, input: PreviewCloseInput) -> Result<(), Never> {
    server.preview.close_tabs(&input);
    Ok(())
}

pub(super) async fn list(
    server: Arc<Server>,
    input: PreviewListInput,
) -> Result<PreviewListResult, Never> {
    Ok(server.preview.list(input.thread_id.as_str()))
}

pub(super) async fn clear_profile(
    server: Arc<Server>,
    input: PreviewClearProfileInput,
) -> Result<(), PreviewClearProfileError> {
    server.preview.clear_profile(&input.profile_id).await
}

/// The profiles of an app count while it is connected.
pub(super) async fn report_profiles(
    connection: Arc<Connection>,
    input: PreviewReportProfilesInput,
) -> Result<(), Never> {
    let reporter = connection
        .profiles
        .get_or_init(|| connection.server.preview.profiles());
    reporter.report(input).await;
    Ok(())
}

/// Only a browser inside the client could report about its pages; every page is the server's.
pub(super) async fn report_status(
    _: Arc<Server>,
    input: PreviewReportStatusInput,
) -> Result<(), PreviewError> {
    Err(PreviewError::PreviewControlRequiredError(
        PreviewControlRequiredError {
            tag: lit::PreviewControlRequiredError,
            tab_id: input.tab_id,
        },
    ))
}

pub(super) async fn events(
    server: Arc<Server>,
    _: Empty,
    mut out: Out<m::SubscribePreviewEvents>,
) -> Result<(), End<Never>> {
    let mut events = server.preview.events();
    loop {
        match events.recv().await {
            Ok(event) => out.send(&event).await?,
            // The client reads the lists again when it subscribes again.
            Err(RecvError::Lagged(_) | RecvError::Closed) => return Ok(()),
        }
    }
}
