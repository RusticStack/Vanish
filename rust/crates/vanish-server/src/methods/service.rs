//! Whether this server starts with its computer.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use vanish_contracts::{
    BackgroundService, BackgroundServiceChange, BackgroundServiceError, BackgroundServiceState,
    Empty,
};
use vanish_launch::service::State;

use crate::rpc::blocking;
use crate::server::Server;

fn told(state: State) -> BackgroundService {
    let (state, problem) = match state {
        State::Unavailable(why) => (BackgroundServiceState::Unavailable, Some(why)),
        State::Off => (BackgroundServiceState::Off, None),
        State::On => (BackgroundServiceState::On, None),
        State::Broken(what) => (BackgroundServiceState::Broken, Some(what)),
    };
    BackgroundService { state, problem }
}

/// A server of an SSH connection comes and goes with it.
fn over_ssh() -> BackgroundService {
    told(State::Unavailable(
        "The app starts this server over SSH when it needs it.".to_owned(),
    ))
}

pub(super) async fn state(
    server: Arc<Server>,
    _: Empty,
) -> Result<BackgroundService, BackgroundServiceError> {
    let Some(launch) = server.launch.clone() else {
        return Ok(over_ssh());
    };
    Ok(told(blocking(move || launch.service().state()).await))
}

pub(super) async fn change(
    server: Arc<Server>,
    input: BackgroundServiceChange,
) -> Result<BackgroundService, BackgroundServiceError> {
    let Some(launch) = server.launch.clone() else {
        return Ok(over_ssh());
    };
    let changed = blocking(move || {
        let service = launch.service();
        if input.enabled {
            service.install()?
        } else {
            service.remove()?
        }
        Ok(told(service.state()))
    });
    let changed = changed.await.map_err(|message| BackgroundServiceError {
        tag: Default::default(),
        message,
    })?;
    server.is_service.store(input.enabled, Ordering::Relaxed);
    Ok(changed)
}
