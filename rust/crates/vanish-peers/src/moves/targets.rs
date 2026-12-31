//! Only the public catalog of the program can identify a sign-in. Instance ids and display
//! names are local to each server.

use sha2::{Digest as _, Sha256};
use vanish_contracts::{
    EnvironmentId, OrchestrationV2AppThread, ProjectId, ProviderInstanceId, ServerProvider,
    ServerProviderAuthStatus, ServerProviderAvailability, ServerProviderState, ServerSettings,
};
use vanish_core::decide::queue::disabled_for_project;

use super::{Choice, Prospect, Question, Target};
use crate::Host;

pub(super) const CHANGED: &str =
    "The destination account, model or project changed. Check the move again.";
pub(super) const UPDATE: &str =
    "Choose the destination account and project again after updating Vanish on both machines.";

fn signed_in(provider: &ServerProvider) -> bool {
    provider.enabled
        && provider.installed
        && provider.auth.status == ServerProviderAuthStatus::Authenticated
        && !matches!(
            provider.status,
            ServerProviderState::Disabled | ServerProviderState::Error
        )
        && provider.availability != Some(ServerProviderAvailability::Unavailable)
}

fn identity(provider: &ServerProvider) -> Option<String> {
    if !signed_in(provider) {
        return None;
    }
    if provider.driver.as_str() == "devReplay" {
        return Some("replay".to_owned());
    }
    let auth = &provider.auth;
    // A plan name such as "Claude Pro" is shared by many different sign-ins.
    let email = auth.email.as_deref()?.trim().to_lowercase();
    if email.is_empty() || auth.endpoint_unknown == Some(true) {
        return None;
    }
    let public = serde_json::to_vec(&(
        &provider.driver,
        email,
        &auth.workspace_id,
        &auth.r#type,
        &auth.label,
        &auth.endpoint,
        auth.endpoint_unknown,
    ))
    .ok()?;
    let digest = Sha256::digest(public);
    Some(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn label(provider: &ServerProvider) -> String {
    let name = provider
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let auth = &provider.auth;
    let public = auth
        .email
        .as_deref()
        .or(auth.label.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (name, public) {
        (Some(name), Some(who)) if name != who => format!("{name} · {who}"),
        (_, Some(who)) => who.to_owned(),
        (Some(name), _) => name.to_owned(),
        _ => super::arrive::provider_name(provider.driver.as_str()).to_owned(),
    }
}

impl Question {
    pub(super) fn for_thread(
        host: &dyn Host,
        thread: &OrchestrationV2AppThread,
    ) -> Result<Self, &'static str> {
        let providers = host.providers();
        let selection = &thread.model_selection;
        let provider = providers
            .iter()
            .find(|p| p.instance_id == selection.instance_id)
            .ok_or("The account of this thread is gone.")?;
        Ok(Self {
            driver: provider.driver.clone(),
            source_identity: identity(provider),
            model: selection.model.clone(),
            runtime_mode: thread.runtime_mode,
            interaction_mode: thread.interaction_mode,
            repository: None,
            project_id: None,
        })
    }

    pub(super) fn for_target(target: &Target) -> Self {
        Self {
            driver: target.driver.clone(),
            model: target.model.clone(),
            runtime_mode: target.runtime_mode,
            interaction_mode: target.interaction_mode,
            source_identity: None,
            repository: target.repository.clone(),
            project_id: target.project.as_ref().map(|p| p.id.clone()),
        }
    }

    pub(super) fn accepts(&self, target: &Target) -> bool {
        target.driver == self.driver
            && target.model == self.model
            && target.runtime_mode == self.runtime_mode
            && target.interaction_mode == self.interaction_mode
            && target.repository == self.repository
            && target.project.is_some() == self.repository.is_some()
            && self
                .project_id
                .as_ref()
                .is_none_or(|id| target.project.as_ref().is_some_and(|p| p.id == *id))
    }

    pub(super) fn offers(
        &self,
        here: &EnvironmentId,
        providers: &[ServerProvider],
        settings: &ServerSettings,
        project: Option<&Choice>,
        scratch: Option<&ProjectId>,
        blocked: Option<&str>,
    ) -> Vec<Target> {
        let project_id = project.map(|p| &p.id).or(scratch);
        let own = project_id
            .and_then(|id| settings.project_settings_overrides.get(id))
            .and_then(|settings| settings.provider_instances.as_ref());
        providers
            .iter()
            .filter(|provider| {
                if provider.driver != self.driver || !signed_in(provider) {
                    return false;
                }
                // Settings may have changed before the catalog has been republished.
                settings
                    .provider_instances
                    .get(&provider.instance_id)
                    .map_or_else(
                        || provider.instance_id.as_str() == self.driver.as_str(),
                        |instance| instance.driver == self.driver,
                    )
            })
            .map(|provider| {
                let project_enabled = own
                    .and_then(|accounts| accounts.get(&provider.instance_id))
                    .and_then(|account| account.enabled);
                let disabled = match project_id {
                    Some(id) => disabled_for_project(settings, id, &provider.instance_id),
                    None => settings
                        .provider_instances
                        .get(&provider.instance_id)
                        .is_some_and(|instance| {
                            instance.enabled == Some(false)
                                || instance
                                    .config
                                    .as_ref()
                                    .and_then(|config| config.get("enabled"))
                                    .and_then(serde_json::Value::as_bool)
                                    == Some(false)
                        }),
                };
                let model_available = provider.models_retained != Some(true)
                    && provider.models_incomplete != Some(true)
                    && provider.models.iter().any(|model| {
                        !model.is_custom
                            && (model.slug == self.model
                                || model
                                    .aliases
                                    .iter()
                                    .flatten()
                                    .any(|alias| alias == &self.model))
                    });
                let unsupported = provider
                    .supported_runtime_modes
                    .as_ref()
                    .is_some_and(|modes| !modes.is_empty() && !modes.contains(&self.runtime_mode));
                let identity = identity(provider);
                let reason = if let Some(reason) = blocked {
                    Some(reason.to_owned())
                } else if identity.is_none() {
                    Some("The provider has not confirmed which account is signed in.".to_owned())
                } else if disabled || project_enabled == Some(false) {
                    Some("This account is disabled for this project.".to_owned())
                } else if !model_available {
                    Some(format!("This account does not offer {}.", self.model))
                } else if unsupported {
                    Some("This account does not support the thread's access mode.".to_owned())
                } else {
                    None
                };
                Target {
                    environment_id: here.clone(),
                    driver: self.driver.clone(),
                    instance_id: provider.instance_id.clone(),
                    label: label(provider),
                    identity,
                    model: self.model.clone(),
                    model_available,
                    runtime_mode: self.runtime_mode,
                    interaction_mode: self.interaction_mode,
                    repository: self.repository.clone(),
                    project: project.cloned(),
                    project_enabled,
                    reason,
                }
            })
            .collect()
    }
}

impl Prospect {
    pub(super) fn verify(&self, target: &Target) -> Result<(), String> {
        if let Some(reason) = &self.refusal {
            return Err(reason.clone());
        }
        if target.identity.is_none()
            || target.reason.is_some()
            || !target.model_available
            || !self.targets.contains(target)
        {
            return Err(CHANGED.to_owned());
        }
        Ok(())
    }
}

/// A hint only. The client sends back the full account and project the user saw.
pub(super) fn suggested(targets: &[Target], origin: Option<&str>) -> Option<ProviderInstanceId> {
    let identity = origin?;
    let found = targets
        .iter()
        .find(|t| t.identity.as_deref() == Some(identity))?;
    let ambiguous = targets.iter().any(|t| {
        t.instance_id != found.instance_id
            && (t.identity == found.identity || t.label.eq_ignore_ascii_case(&found.label))
    });
    (!ambiguous).then(|| found.instance_id.clone())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;
    use vanish_contracts::{ProviderDriverKind, ProviderInteractionMode, RuntimeMode};

    use super::*;

    fn provider(id: &str, email: &str) -> ServerProvider {
        serde_json::from_value(json!({
            "instanceId": id, "driver": "codex", "displayName": "Work",
            "auth": { "status": "authenticated", "email": email, "workspaceId": "team" },
            "status": "ready", "enabled": true, "installed": true, "version": null,
            "checkedAt": "2026-01-01T00:00:00.000Z",
            "models": [{ "slug": "one", "name": "One", "isCustom": false, "capabilities": null }],
        }))
        .unwrap()
    }

    fn prospect(providers: &[ServerProvider]) -> Prospect {
        let question = Question {
            driver: ProviderDriverKind::new("codex").unwrap(),
            model: "one".into(),
            runtime_mode: RuntimeMode::FullAccess,
            interaction_mode: ProviderInteractionMode::Default,
            source_identity: None,
            repository: Some("example.com/harbor".into()),
            project_id: None,
        };
        let project = Choice {
            id: ProjectId::new("project-one").unwrap(),
            title: "Harbor".into(),
            workspace_root: "D:/harbor".into(),
        };
        let mut settings = ServerSettings::default();
        for provider in providers {
            settings.provider_instances.insert(
                provider.instance_id.clone(),
                serde_json::from_value(json!({ "driver": "codex" })).unwrap(),
            );
        }
        let targets = question.offers(
            &EnvironmentId::new("laptop").unwrap(),
            providers,
            &settings,
            Some(&project),
            None,
            None,
        );
        Prospect {
            targets,
            projects: vec![project],
            refusal: None,
        }
    }

    #[test]
    fn only_a_unique_public_identity_can_be_suggested() {
        let local = provider("codex", "user@example.test");
        let same_id = provider("codex", "another@example.test");
        let other_id = provider("office", "user@example.test");
        let origin = identity(&local);
        let remote = prospect(&[same_id.clone(), other_id.clone()]);
        let mut generic = local.clone();
        generic.auth.email = None;
        generic.auth.label = Some("Plan".to_owned());
        assert!(identity(&generic).is_none());
        let unchecked = prospect(&[generic]);
        assert!(unchecked.verify(&unchecked.targets[0]).is_err());
        assert_eq!(
            suggested(&remote.targets, origin.as_deref()),
            Some(other_id.instance_id.clone())
        );
        assert!(suggested(&remote.targets, None).is_none());
        let only_wrong = prospect(&[same_id]);
        assert!(suggested(&only_wrong.targets, origin.as_deref()).is_none());
        let duplicated = prospect(&[other_id, local]);
        assert!(suggested(&duplicated.targets, origin.as_deref()).is_none());
        assert_ne!(
            duplicated.targets[0].instance_id,
            duplicated.targets[1].instance_id
        );
        assert!(duplicated.verify(&duplicated.targets[1]).is_ok());
    }

    #[test]
    fn a_disappearing_account_or_model_is_never_replaced_by_another() {
        let chosen = provider("office", "user@example.test");
        let other = provider("personal", "personal@example.test");
        let before = prospect(std::slice::from_ref(&chosen));
        let confirmed = &before.targets[0];
        assert!(prospect(&[other]).verify(confirmed).is_err());
        let mut changed = chosen.clone();
        changed.auth.workspace_id = Some("different".to_owned());
        assert!(prospect(&[changed]).verify(confirmed).is_err());
        let mut unknown = chosen.clone();
        unknown.auth.status = ServerProviderAuthStatus::Unknown;
        assert!(prospect(&[unknown]).targets.is_empty());
        let mut missing = chosen.clone();
        missing.models.clear();
        let now = prospect(&[missing]);
        assert!(!now.targets[0].model_available);
        assert!(now.verify(confirmed).is_err());
        assert!(now.verify(&now.targets[0]).is_err());
        let mut retained = chosen;
        retained.models_retained = Some(true);
        assert!(prospect(&[retained]).verify(confirmed).is_err());
    }
}
