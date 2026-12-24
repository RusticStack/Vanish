//! Which account and model answer a request.
//!
//! The user's choice is taken unless it cannot work. A used-up limit never moves a request to
//! another account: only another model of the same one is tried. An account that is off, missing
//! or signed out is replaced by the chat's own account and by no other.

use jiff::Timestamp;
use vanish_contracts::{
    BranchNamingMode, ModelSelection, ProjectId, ProviderInstanceId, ServerProvider,
    ServerProviderAuthStatus, ServerProviderAvailability, ServerProviderModel, ServerProviderState,
    ServerProviderUsageWindow, ServerSettings,
    ServerSettingsFullWireProjectSettingsOverridesValue as Overrides,
    SourceControlWritingStyleSettings,
};

const CLAUDE: &str = "claudeAgent";
const CODEX: &str = "codex";
const ANTIGRAVITY: &str = "antigravity";
/// Weekly allowances of a single Claude model.
const SCOPED_WINDOW: &str = "seven_day_";

/// The cheap model of a kind of account, for work the user did not pick a model for.
fn default_model(driver: &str) -> Option<&'static str> {
    match driver {
        CODEX => Some("gpt-6-luna"),
        CLAUDE => Some("claude-haiku-5-5"),
        // An alias of the model the account advertises.
        ANTIGRAVITY => Some("antigravity-default"),
        _ => None,
    }
}

pub(crate) struct Chooser<'a> {
    pub accounts: &'a [ServerProvider],
    pub settings: &'a ServerSettings,
    pub project: Option<&'a ProjectId>,
    pub now: Timestamp,
}

impl Chooser<'_> {
    pub(crate) fn account(&self, id: &ProviderInstanceId) -> Option<&ServerProvider> {
        self.accounts.iter().find(|a| a.instance_id == *id)
    }

    /// Whether the account is on in this project.
    fn is_on(&self, id: &ProviderInstanceId) -> bool {
        let in_project = self.in_project(|o| o.provider_instances.as_ref()?.get(id)?.enabled);
        in_project.unwrap_or_else(|| {
            self.settings.provider_instances.get(id).map_or_else(
                || id.as_str() != ANTIGRAVITY,
                |config| {
                    let inner = config
                        .config
                        .as_ref()
                        .and_then(|inner| inner.get("enabled")?.as_bool());
                    // A saved "off" wins wherever it stands.
                    config.enabled != Some(false)
                        && inner != Some(false)
                        && config
                            .enabled
                            .or(inner)
                            .unwrap_or(config.driver.as_str() != ANTIGRAVITY)
                },
            )
        })
    }

    /// What the project sets for itself.
    fn in_project<'b, T>(&'b self, read: impl FnOnce(&'b Overrides) -> Option<T>) -> Option<T> {
        let overrides = &self.settings.project_settings_overrides;
        read(overrides.get(self.project?)?)
    }

    pub(crate) fn title_instructions(&self) -> &str {
        self.in_project(|o| o.thread_title_instructions.as_deref())
            .unwrap_or(&self.settings.thread_title_instructions)
    }

    pub(crate) fn writing_style(&self) -> &SourceControlWritingStyleSettings {
        self.in_project(|o| o.source_control_writing_style.as_ref())
            .unwrap_or(&self.settings.source_control_writing_style)
    }

    /// How branches are named: the mode, the user's folder and the user's instructions.
    pub(crate) fn branch_naming(&self) -> (BranchNamingMode, &str, &str) {
        (
            self.in_project(|o| o.branch_naming_mode)
                .unwrap_or(self.settings.branch_naming_mode),
            self.in_project(|o| o.branch_name_prefix.as_deref())
                .unwrap_or(&self.settings.branch_name_prefix),
            self.in_project(|o| o.branch_name_instructions.as_deref())
                .unwrap_or(&self.settings.branch_name_instructions),
        )
    }

    pub(crate) fn is_claude(&self, id: &ProviderInstanceId) -> bool {
        id.as_str() == CLAUDE
            || self
                .account(id)
                .is_some_and(|a| a.driver.as_str() == CLAUDE)
    }

    /// The model the user chose for titles and other short texts.
    pub(crate) fn text_model(&self) -> ModelSelection {
        self.in_project(|o| o.text_generation_model_selection.clone())
            .filter(|chosen| self.is_on(&chosen.instance_id))
            .unwrap_or_else(|| self.settings.text_generation_model_selection.clone())
    }

    /// The model the user chose for commit messages and branch names.
    pub(crate) fn writer_model(&self) -> ModelSelection {
        let in_project = self.in_project(|o| match &o.source_control_writer_model_selection {
            Some(Some(chosen)) if !self.is_on(&chosen.instance_id) => None,
            chosen => chosen.clone(),
        });
        in_project
            .unwrap_or_else(|| self.settings.source_control_writer_model_selection.clone())
            .filter(|chosen| {
                self.is_on(&chosen.instance_id)
                    && self
                        .account(&chosen.instance_id)
                        .is_some_and(|account| account.enabled && can_write(account))
            })
            .unwrap_or_else(|| self.text_model())
    }

    /// The user's default model for new chats in this project.
    fn chat_default(&self) -> Option<ModelSelection> {
        self.in_project(|o| o.default_model_selection.clone())
            .unwrap_or_else(|| self.settings.default_model_selection.clone())
    }

    /// The choice, or what stands in for it. `None` when nothing the user chose can answer.
    pub(crate) fn choose(
        &self,
        chosen: ModelSelection,
        chat: Option<&ModelSelection>,
    ) -> Option<ModelSelection> {
        let account = self.account(&chosen.instance_id);
        let is_on = self.is_on(&chosen.instance_id) && account.is_some_and(|a| a.enabled);
        if is_on && account.is_some_and(|account| !fails(account, &chosen.model)) {
            let exhausted =
                account.is_some_and(|account| self.used_up(account, &chosen.model).is_some());
            if !exhausted {
                return Some(chosen);
            }
            let other = self.stand_in(&chosen.instance_id, chat, Some(&chosen.model));
            return Some(other.unwrap_or(chosen));
        }
        let own = chat.cloned().or_else(|| self.chat_default());
        let own = own.filter(|own| own.instance_id != chosen.instance_id);
        own.and_then(|own| self.stand_in(&own.instance_id, Some(&own), None))
            // A signed-out program says so itself, which is what the user should read.
            .or_else(|| is_on.then_some(chosen))
    }

    /// A model of the account that can answer now, other than `besides`.
    fn stand_in(
        &self,
        id: &ProviderInstanceId,
        chat: Option<&ModelSelection>,
        besides: Option<&str>,
    ) -> Option<ModelSelection> {
        let account = self.account(id)?;
        if !account.enabled
            || !self.is_on(id)
            || !account.installed
            || account.auth.status == ServerProviderAuthStatus::Unauthenticated
            || account.status == ServerProviderState::Error
            || !can_write(account)
        {
            return None;
        }
        // A model the user added may be the only one the account's endpoint serves.
        let own = [chat.cloned(), self.chat_default()]
            .into_iter()
            .flatten()
            .filter(|own| {
                own.instance_id == *id && model(account, &own.model).is_some_and(|m| m.is_custom)
            });
        let cheap = default_model(account.driver.as_str()).map(|model| ModelSelection {
            instance_id: id.clone(),
            model: model.to_owned(),
            options: None,
        });
        own.chain(cheap).find(|candidate| {
            besides != Some(candidate.model.as_str())
                && model(account, &candidate.model)
                    .is_none_or(|m| m.supports_text_generation != Some(false))
                && self.used_up(account, &candidate.model).is_none()
        })
    }

    /// The used-up allowance that stops this model.
    fn used_up<'b>(
        &self,
        account: &'b ServerProvider,
        slug: &str,
    ) -> Option<&'b ServerProviderUsageWindow> {
        let windows = &account.usage_limits.as_ref()?.windows;
        let driver = account.driver.as_str();
        let has = |ids: [&str; 2]| windows.iter().any(|w| ids.contains(&w.id.as_str()));
        // Money spent beyond a plan is a limit only for accounts without a plan's windows.
        let beyond_plan = match driver {
            CODEX if has(["primary", "secondary"]) => Some("individual"),
            CLAUDE if has(["five_hour", "seven_day"]) => Some("monthly_spend"),
            _ => None,
        };
        let mut exhausted = windows.iter().filter(|window| {
            Some(window.id.as_str()) != beyond_plan
                && window.used_percent >= 100.0
                && window
                    .resets_at
                    .as_deref()
                    .and_then(|at| at.parse::<Timestamp>().ok())
                    .is_none_or(|at| at > self.now)
        });
        match driver {
            CLAUDE => exhausted.find(|window| {
                window
                    .id
                    .strip_prefix(SCOPED_WINDOW)
                    .is_none_or(|scope| scope_token(slug).contains(scope))
            }),
            ANTIGRAVITY => {
                let slug = account
                    .models
                    .iter()
                    .find(|m| m.aliases.iter().flatten().any(|alias| alias == slug))
                    .map_or(slug, |m| &m.slug);
                // Gemini and the other makers' models have an allowance each.
                let family = ["gemini-", "claude-", "gpt-"]
                    .into_iter()
                    .find(|family| slug.starts_with(family));
                exhausted.find(|window| {
                    let pool = ["gemini-", "3p-"]
                        .into_iter()
                        .find(|pool| window.id.starts_with(pool));
                    pool.is_none()
                        || family.is_none()
                        || (pool == Some("gemini-")) == (family == Some("gemini-"))
                })
            }
            _ => exhausted.next(),
        }
    }
}

fn model<'a>(account: &'a ServerProvider, slug: &str) -> Option<&'a ServerProviderModel> {
    account.models.iter().find(|m| m.slug == slug)
}

fn can_write(account: &ServerProvider) -> bool {
    account.availability != Some(ServerProviderAvailability::Unavailable)
        && account.supports_text_generation != Some(false)
}

/// Whether a run is known to fail. Only a failed check counts: before the first one an account
/// is not installed either.
fn fails(account: &ServerProvider, slug: &str) -> bool {
    account.supports_text_generation == Some(false)
        || model(account, slug).is_some_and(|m| m.supports_text_generation == Some(false))
        || (account.status == ServerProviderState::Error
            && (!account.installed
                || account.auth.status == ServerProviderAuthStatus::Unauthenticated))
}

fn scope_token(name: &str) -> String {
    let mut token = String::with_capacity(name.len());
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            token.push(c);
        } else if !token.ends_with('_') {
            token.push('_');
        }
    }
    token
}
