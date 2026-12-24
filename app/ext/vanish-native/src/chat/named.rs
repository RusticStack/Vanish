//! The skills and models that a text of a chat names.

use std::sync::Arc;

use nsh_core::prelude::*;
use vanish_client::chat::Mentions;
use vanish_client::{ChatSnapshot, ServerConfig, ServerSnapshot};

use super::rows::shared;
use crate::threads::Provider;

/// What the card of a named skill or model says.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatNamed {
    pub label: SharedString,
    /// What a skill does, or where a model comes from.
    pub detail: Option<SharedString>,
    /// The file with the instructions of a skill.
    pub path: Option<SharedString>,
    pub provider: Option<Provider>,
}

/// The names a chat's messages may use, read again when its server or its account changes.
#[derive(Default)]
pub struct Names {
    read_from: Option<(Arc<ServerConfig>, String, Option<String>)>,
    all: Mentions,
    /// Counts their changes, so that the texts are looked at again.
    pub version: f64,
}

/// The folder the agent works in.
fn folder(server: &ServerSnapshot, snapshot: &ChatSnapshot) -> Option<String> {
    let thread = server.chats.threads.get(&snapshot.key.thread)?;
    thread.worktree_path.clone().or_else(|| {
        let project = server.chats.projects.get(thread.project_id.as_str())?;
        Some(project.workspace_root.clone())
    })
}

impl Names {
    pub fn follow(&mut self, server: Option<&ServerSnapshot>, snapshot: &ChatSnapshot) {
        let config = server.and_then(|server| server.config.clone());
        let (Some(server), Some(config), Some(data)) = (server, config, snapshot.data.as_deref())
        else {
            return;
        };
        let instance = data.thread.model_selection.instance_id.as_str();
        let folder = folder(server, snapshot);
        let is_same = self.read_from.as_ref().is_some_and(|(before, at, place)| {
            Arc::ptr_eq(before, &config) && at == instance && *place == folder
        });
        if is_same {
            return;
        }
        let all = Mentions::read(&config, instance, folder.as_deref());
        self.read_from = Some((config, instance.to_owned(), folder));
        if all != self.all {
            self.all = all;
            self.version += 1.0;
        }
    }

    pub const fn all(&self) -> &Mentions {
        &self.all
    }

    pub fn skill(&self, name: &str) -> Option<ChatNamed> {
        let skill = self.all.skill(name)?;
        Some(ChatNamed {
            label: shared(&skill.label),
            detail: skill.description.as_ref().map(shared),
            path: skill.path.as_ref().map(shared),
            provider: None,
        })
    }

    /// `mention` is the account and the model, `codex/gpt-6`.
    pub fn model(&self, mention: &str) -> Option<ChatNamed> {
        let (instance, slug) = mention.split_once('/')?;
        let model = self.all.model(instance, slug)?;
        Some(ChatNamed {
            label: shared(&model.label),
            detail: Some(shared(&model.from)),
            path: None,
            provider: crate::sidebar::driver(&model.driver),
        })
    }
}
