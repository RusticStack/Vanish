//! The "Replay (dev)" account: recorded turns played by the server itself, for work on the
//! interface. Replaces the status part of `DevReplayDriver.ts`.

use std::sync::{Mutex, PoisonError};

use vanish_contracts::{
    ModelCapabilities, ServerProvider, ServerProviderAuthStatus as Auth, ServerProviderModel,
    ServerProviderState as State,
};

use crate::models::plain_model;
use crate::snapshot;

/// A scene the replay agent can play, offered as a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Default)]
pub struct ReplayAccount {
    scenes: Mutex<Vec<Scene>>,
}

impl ReplayAccount {
    pub(crate) fn show(&self, scenes: Vec<Scene>) {
        *self.scenes.lock().unwrap_or_else(PoisonError::into_inner) = scenes;
    }

    pub(crate) fn describe(&self, mut provider: ServerProvider, status: State) -> ServerProvider {
        let scenes = self.scenes.lock().unwrap_or_else(PoisonError::into_inner);
        provider.models = scenes
            .iter()
            .map(|scene| ServerProviderModel {
                capabilities: Some(ModelCapabilities {
                    option_descriptors: Some(Vec::new()),
                    ..ModelCapabilities::default()
                }),
                ..plain_model(&scene.id, &scene.name)
            })
            .collect();
        provider.installed = true;
        provider.enabled = status != State::Disabled;
        provider.status = status;
        provider.auth = snapshot::auth(Auth::Authenticated);
        provider.setup = None;
        // Titles and other generated text go to a real provider instead.
        provider.supports_text_generation = Some(false);
        provider
    }
}
