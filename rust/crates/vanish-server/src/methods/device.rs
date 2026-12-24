//! Android emulators and phones beside the chat.

use std::sync::Arc;

use vanish_contracts::{
    DeviceActionInput, DeviceCloseInput, DeviceDetail, DeviceElements, DeviceError,
    DeviceOpenInput, DeviceServiceState, DeviceSession, DeviceTargetInput, Empty, Never,
    methods as m,
};

use crate::rpc::{End, Out};
use crate::server::Server;

pub(super) async fn list(
    server: Arc<Server>,
    _: Empty,
) -> Result<DeviceServiceState, DeviceError> {
    let state = server.devices.list().await?;
    Ok(DeviceServiceState::clone(&state))
}

pub(super) async fn open(
    server: Arc<Server>,
    input: DeviceOpenInput,
) -> Result<DeviceSession, DeviceError> {
    let DeviceOpenInput {
        thread_id,
        device_id,
    } = input;
    server.devices.open(thread_id, &device_id, false).await
}

pub(super) async fn close(server: Arc<Server>, input: DeviceCloseInput) -> Result<(), Never> {
    server.devices.close(&input.thread_id, &input.device_id);
    Ok(())
}

pub(super) async fn shutdown(
    server: Arc<Server>,
    input: DeviceTargetInput,
) -> Result<(), DeviceError> {
    server.devices.shutdown(&input.device_id).await
}

pub(super) async fn detail(
    server: Arc<Server>,
    input: DeviceTargetInput,
) -> Result<DeviceDetail, DeviceError> {
    server.devices.detail(&input.device_id).await
}

pub(super) async fn elements(
    server: Arc<Server>,
    input: DeviceTargetInput,
) -> Result<DeviceElements, DeviceError> {
    server.devices.elements(&input.device_id).await
}

pub(super) async fn action(
    server: Arc<Server>,
    input: DeviceActionInput,
) -> Result<DeviceDetail, DeviceError> {
    server.devices.action(&input).await
}

/// The state now and after each change; a client that is slow gets the newest.
pub(super) async fn states(
    server: Arc<Server>,
    _: Empty,
    mut out: Out<m::SubscribeDeviceState>,
) -> Result<(), End<Never>> {
    let mut states = server.devices.subscribe();
    states.mark_changed();
    while states.changed().await.is_ok() {
        let state = states.borrow_and_update().clone();
        out.send(&state).await?;
    }
    Ok(())
}
