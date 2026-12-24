//! What the app shows about an account, and how a new check is merged with what was known.
//! Replaces `snapshotProbe.ts`, `unavailableProviderSnapshot.ts`, `providerStatusCache.ts` and the
//! merging in `ProviderRegistry.ts`.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use vanish_contracts::{
    DateTimeUtc, ProviderDriverKind, ProviderInstanceId, ProviderOptionDescriptor, RuntimeMode,
    ServerProvider, ServerProviderAuth, ServerProviderAuthStatus as Auth,
    ServerProviderAvailability, ServerProviderModel, ServerProviderSetup,
    ServerProviderSlashCommand, ServerProviderState as State, ServerProviderWorkspaceSnapshot,
};

use crate::instances::Driver;
use crate::version::alphabetical;

/// How many folders' commands and skills are kept per account.
const MAX_WORKSPACES: usize = 16;

/// The time now.
pub(crate) fn clock() -> DateTimeUtc {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis())
        .ok()
        .and_then(|millis| DateTimeUtc::from_epoch_millis(millis).ok())
        .unwrap_or_default()
}

/// The time now, as snapshots write it.
pub(crate) fn now() -> String {
    clock().to_string()
}

pub(crate) fn compact_command() -> ServerProviderSlashCommand {
    ServerProviderSlashCommand {
        name: "compact".to_owned(),
        description: Some("Summarize the conversation and reduce context usage".to_owned()),
        input: None,
    }
}

/// An account with nothing known about the person behind it.
pub(crate) fn auth(status: Auth) -> ServerProviderAuth {
    ServerProviderAuth {
        status,
        r#type: None,
        label: None,
        email: None,
        subscription_sharing: None,
        profile_id: None,
        workspace_id: None,
        endpoint: None,
        endpoint_unknown: None,
    }
}

/// How a driver presents itself.
#[derive(Debug, Clone, Default)]
pub(crate) struct Presentation {
    pub interaction_mode_toggle: Option<bool>,
    pub reports_context_window: Option<bool>,
    pub runtime_modes: Option<Vec<RuntimeMode>>,
    pub conversation_rollback: Option<bool>,
}

/// A snapshot that says nothing yet about the program.
pub(crate) fn blank(
    id: &ProviderInstanceId,
    driver: &ProviderDriverKind,
    display_name: &str,
    checked_at: String,
) -> ServerProvider {
    ServerProvider {
        mcp_startup_failures: None,
        instance_id: id.clone(),
        driver: driver.clone(),
        display_name: Some(display_name.to_owned()),
        accent_color: None,
        continuation: None,
        show_interaction_mode_toggle: None,
        reports_context_window: None,
        supported_runtime_modes: None,
        supports_conversation_rollback: None,
        supports_text_generation: None,
        investigates_checkout: None,
        setup: Some(ServerProviderSetup {
            can_authenticate: false,
            can_install: false,
            documentation_url: None,
        }),
        runtime_paths: None,
        enabled: true,
        installed: false,
        version: None,
        installed_version: None,
        status: State::Warning,
        auth: auth(Auth::Unknown),
        checked_at,
        message: None,
        availability: None,
        unavailable_reason: None,
        models: Vec::new(),
        models_retained: None,
        models_incomplete: None,
        update_required_models: None,
        slash_commands: Vec::new(),
        skills: Vec::new(),
        workspace_snapshots: None,
        workspace_rescanned_at: None,
        usage_limits: None,
        version_advisory: None,
        compatibility_advisory: None,
        update_state: None,
        catalog_digest: None,
        loaded_catalog_digest: None,
    }
}

impl Presentation {
    pub(crate) fn apply(self, snapshot: &mut ServerProvider) {
        snapshot.show_interaction_mode_toggle = self.interaction_mode_toggle;
        snapshot.reports_context_window = self.reports_context_window;
        snapshot.supported_runtime_modes = self.runtime_modes;
        snapshot.supports_conversation_rollback = self.conversation_rollback;
    }
}

/// An account of the settings that cannot be used.
#[must_use]
pub fn unavailable(
    id: &ProviderInstanceId,
    driver: &ProviderDriverKind,
    display_name: Option<&str>,
    accent_color: Option<&str>,
    reason: &str,
    checked_at: String,
) -> ServerProvider {
    let display_name = display_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .or_else(|| Driver::parse(driver.as_str()).map(Driver::display_name))
        .unwrap_or(driver.as_str());
    ServerProvider {
        accent_color: accent_color
            .filter(|color| !color.is_empty())
            .map(str::to_owned),
        setup: None,
        enabled: false,
        status: State::Disabled,
        message: Some(reason.to_owned()),
        availability: Some(ServerProviderAvailability::Unavailable),
        unavailable_reason: Some(reason.to_owned()),
        ..blank(id, driver, display_name, checked_at)
    }
}

fn has_options(model: &ServerProviderModel) -> bool {
    model
        .capabilities
        .as_ref()
        .and_then(|capabilities| capabilities.option_descriptors.as_ref())
        .is_some_and(|descriptors| !descriptors.is_empty())
}

/// A choice that comes without its present value keeps the known one while it is still offered.
fn keep_choices(model: &mut ServerProviderModel, previous: &ServerProviderModel) {
    let known = crate::models::options::descriptors(previous.capabilities.as_ref());
    let descriptors = model
        .capabilities
        .as_mut()
        .and_then(|capabilities| capabilities.option_descriptors.as_mut());
    for descriptor in descriptors.into_iter().flatten() {
        if let ProviderOptionDescriptor::Select(select) = descriptor
            && select.current_value.is_none()
            && let Some(value) = crate::models::options::select(known, &select.id)
                .and_then(|known| known.current_value.as_ref())
            && select.options.iter().any(|option| option.id == *value)
        {
            select.current_value = Some(value.clone());
        }
    }
}

/// Whether models the new check does not list are kept.
fn keeps_missing_models(next: &ServerProvider) -> bool {
    let warning = next.status == State::Warning;
    let driver = match Driver::parse(next.driver.as_str()) {
        // Claude Code keeps one list of gateway models per folder, for one address at a time, so
        // a good check can miss this account's after another one used the folder.
        Some(Driver::Claude) => {
            return next.status != State::Ready || next.models_incomplete == Some(true);
        }
        Some(driver @ (Driver::Codex | Driver::Antigravity)) => driver,
        _ => return !(next.installed && next.status == State::Ready),
    };
    if !next.enabled || next.auth.status == Auth::Unauthenticated {
        return false;
    }
    let first_check_pending = !next.installed && warning;
    // Codex can end its check with a warning before it lists any models.
    let unfinished =
        next.installed && (next.status == State::Error || (driver == Driver::Codex && warning));
    // Antigravity's check neither signs in nor lists models.
    let unverified = driver == Driver::Antigravity && warning && next.auth.status == Auth::Unknown;
    first_check_pending || unfinished || unverified
}

fn merge_models(next: &mut ServerProvider, previous: &[ServerProviderModel]) {
    let too_new: HashSet<&str> = next
        .update_required_models
        .iter()
        .flatten()
        .map(|model| model.slug.as_str())
        .collect();
    let mut kept: Vec<ServerProviderModel> = if keeps_missing_models(next) {
        previous
            .iter()
            .filter(|model| !model.is_custom && !too_new.contains(model.slug.as_str()))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let keep_default = !next.models.is_empty()
        && !next
            .models
            .iter()
            .any(|model| model.is_default == Some(true));
    for model in &mut next.models {
        kept.retain(|known| known.slug != model.slug);
        let Some(known) = previous.iter().find(|known| known.slug == model.slug) else {
            continue;
        };
        if !has_options(model) && has_options(known) {
            model.capabilities.clone_from(&known.capabilities);
        } else {
            keep_choices(model, known);
        }
        if keep_default && known.is_default == Some(true) {
            model.is_default = Some(true);
            let mut aliases = model.aliases.take().unwrap_or_default();
            for alias in known.aliases.iter().flatten() {
                if !aliases.contains(alias) {
                    aliases.push(alias.clone());
                }
            }
            model.aliases = (!aliases.is_empty()).then_some(aliases);
        }
    }
    next.models.append(&mut kept);
}

/// Antigravity's check only starts the program; a sign-in that was seen working stays shown.
fn carry_antigravity_account(previous: &ServerProvider, next: &mut ServerProvider) {
    let same_kind = next.auth.r#type.is_none() || next.auth.r#type == previous.auth.r#type;
    if next.driver.as_str() != "antigravity"
        || previous.driver != next.driver
        || !next.enabled
        || next.auth.status != Auth::Unknown
        || previous.auth.status != Auth::Authenticated
        || !same_kind
        || (!next.installed && next.status != State::Warning)
    {
        return;
    }
    next.auth = previous.auth.clone();
    if next.installed && next.status == State::Warning {
        next.status = State::Ready;
        next.message = None;
    }
}

/// One failed check after a good one is often a passing problem, so the known models stay offered.
fn retains_models(previous: &ServerProvider, next: &ServerProvider) -> bool {
    next.enabled
        && next.installed
        && matches!(next.status, State::Error | State::Warning)
        && next.auth.status != Auth::Unauthenticated
        && !next.models.is_empty()
        && (previous.status == State::Ready
            || (previous.models_retained == Some(true) && previous.checked_at == next.checked_at))
}

/// A new check, completed with what the previous one knew.
#[must_use]
pub fn merge(previous: Option<&ServerProvider>, mut next: ServerProvider) -> ServerProvider {
    let Some(previous) = previous
        .filter(|previous| previous.auth.subscription_sharing == next.auth.subscription_sharing)
    else {
        return next;
    };
    let signed_out = next.auth.status == Auth::Unauthenticated;
    let failed = !next.installed && next.status == State::Error;
    merge_models(&mut next, &previous.models);
    carry_antigravity_account(previous, &mut next);
    let mut known = previous.workspace_snapshots.clone();
    if next.models != previous.models {
        // What a folder adds was compared with the old list.
        for snapshot in known.iter_mut().flatten() {
            snapshot.models_pending = Some(true);
        }
    }
    next.workspace_snapshots = match next.workspace_snapshots.take() {
        None => known,
        Some(own) if !next.enabled || signed_out || failed => Some(own),
        // An account reports only folders its own sessions saw.
        Some(own) => {
            let mut all: Vec<_> = known
                .into_iter()
                .flatten()
                .filter(|known| !own.iter().any(|snapshot| snapshot.cwd == known.cwd))
                .collect();
            all.extend(own);
            Some(newest(all))
        }
    };
    if retains_models(previous, &next) {
        next.models_retained = Some(true);
    }
    if next.workspace_rescanned_at.is_none() {
        next.workspace_rescanned_at
            .clone_from(&previous.workspace_rescanned_at);
    }
    next
}

fn newest(
    mut snapshots: Vec<ServerProviderWorkspaceSnapshot>,
) -> Vec<ServerProviderWorkspaceSnapshot> {
    let extra = snapshots.len().saturating_sub(MAX_WORKSPACES);
    snapshots.drain(..extra);
    snapshots
}

/// Stores what a folder adds to an account. Parts still being read keep their known values.
pub(crate) fn put_workspace(
    provider: &mut ServerProvider,
    mut scan: ServerProviderWorkspaceSnapshot,
) {
    let mut all = provider.workspace_snapshots.take().unwrap_or_default();
    // A scan of another folder has nothing this one may keep.
    let known = all
        .iter()
        .find(|known| known.cwd == scan.cwd && known.fallback_cwd == scan.fallback_cwd);
    if let Some(known) = known {
        if scan.option_descriptors.is_none() {
            scan.option_descriptors
                .clone_from(&known.option_descriptors);
        }
        if scan.slash_commands_pending == Some(true) {
            scan.slash_commands.clone_from(&known.slash_commands);
        }
    }
    if scan.models_pending == Some(true) {
        scan.models = known.and_then(|known| known.models.clone());
    }
    all.retain(|known| known.cwd != scan.cwd);
    all.push(scan);
    provider.workspace_snapshots = Some(newest(all));
}

fn rank(driver: &str) -> usize {
    Driver::DEFAULTS
        .iter()
        .position(|known| known.kind() == driver)
        .unwrap_or(Driver::DEFAULTS.len())
}

/// The order of the app's list.
#[must_use]
pub fn order(left: &ServerProvider, right: &ServerProvider) -> Ordering {
    let name = |provider: &ServerProvider| provider.display_name.clone().unwrap_or_default();
    rank(left.driver.as_str())
        .cmp(&rank(right.driver.as_str()))
        .then_with(|| alphabetical(left.driver.as_str(), right.driver.as_str()))
        .then_with(|| alphabetical(&name(left), &name(right)))
        .then_with(|| alphabetical(left.instance_id.as_str(), right.instance_id.as_str()))
}

/// The last check of a server that ran before, shown until the first check of this one.
#[must_use]
pub fn hydrate(fallback: ServerProvider, cached: ServerProvider) -> ServerProvider {
    if cached.instance_id != fallback.instance_id
        || cached.driver != fallback.driver
        || !fallback.enabled
        || !cached.enabled
        || cached.auth.subscription_sharing != fallback.auth.subscription_sharing
    {
        return fallback;
    }
    let mut models = fallback.models;
    // The settings already gave the user's own models; cached ones could bring removed ones back.
    let added: Vec<_> = cached
        .models
        .into_iter()
        .filter(|model| !model.is_custom && !models.iter().any(|known| known.slug == model.slug))
        .collect();
    models.extend(added);
    if fallback.auth.subscription_sharing == Some(true) {
        for model in &mut models {
            if model.supports_audio_input == Some(true) {
                model.supports_audio_input = Some(false);
            }
        }
    }
    ServerProvider {
        models,
        installed: cached.installed,
        version: cached.version,
        status: cached.status,
        auth: cached.auth,
        checked_at: cached.checked_at,
        slash_commands: cached.slash_commands,
        skills: cached.skills,
        message: cached.message,
        models_incomplete: Some(true),
        ..fallback
    }
}

fn cache_path(folder: &Path, id: &ProviderInstanceId) -> PathBuf {
    folder.join(format!("{id}.json"))
}

/// Reads the last check of an account; a file that cannot be read counts as none.
#[must_use]
pub fn read_cache(folder: &Path, id: &ProviderInstanceId) -> Option<ServerProvider> {
    let path = cache_path(folder, id);
    let text = std::fs::read_to_string(&path).ok()?;
    if text.trim().is_empty() {
        return None;
    }
    serde_json::from_str(&text)
        .inspect_err(
            |error| tracing::warn!(path = %path.display(), %error, "provider status cache ignored"),
        )
        .ok()
}

/// Keeps a check for the next start of the server. Folders and running updates are not kept.
///
/// # Errors
/// If the file cannot be written.
pub fn write_cache(folder: &Path, provider: &ServerProvider) -> io::Result<()> {
    let mut provider = provider.clone();
    provider.update_state = None;
    provider.mcp_startup_failures = None;
    provider.workspace_snapshots = None;
    provider.workspace_rescanned_at = None;
    let mut text = serde_json::to_string_pretty(&provider)?;
    text.push('\n');
    std::fs::create_dir_all(folder)?;
    vanish_settings::files::write_atomic(
        &cache_path(folder, &provider.instance_id),
        text.as_bytes(),
    )
}
