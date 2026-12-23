//! The live runtime policy (`RuntimePolicy.ts`), and the command rules of
//! `CommandPolicy.ts`, which are private to the planners. Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use std::sync::Arc;

use crate::model::{Error, PolicyInput, ResolveRuntimePolicy, RuntimePolicy, SettingsSource};

pub struct LiveRuntimePolicy {
    settings: Arc<dyn SettingsSource>,
}

impl LiveRuntimePolicy {
    #[must_use]
    pub fn new(settings: Arc<dyn SettingsSource>) -> Self {
        Self { settings }
    }
}

impl ResolveRuntimePolicy for LiveRuntimePolicy {
    fn resolve(&self, input: PolicyInput<'_>) -> Result<RuntimePolicy, Error> {
        todo!("package C")
    }
}
