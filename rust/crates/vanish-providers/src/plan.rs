//! A Codex account that spends a ChatGPT plan through OpenAI's "Sign in with ChatGPT" for apps
//! (`setupMode: "managed"`). OpenAI issues the token to Vanish; Codex's own sign-in is not touched.
//! Replaces `CodexManagedProvider.ts`, `CodexManagedRuntime.ts` and the account part of
//! `CodexChatGptAuth.ts`.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use vanish_codex::{ChatGptAccount, ChatGptSignIn, Error, Launch, SignInAttempt, use_chatgpt_plan};
use vanish_contracts::{
    ProviderOptionDescriptor, ServerProvider, ServerProviderAuth, ServerProviderAuthStatus as Auth,
    ServerProviderUsageLimits, ServerProviderUsageLimitsExternalUsage,
};

use crate::{snapshot, usage};

/// A process is replaced this long before its token expires.
const MARGIN: Duration = Duration::from_secs(60);
const NOT_SHARED: &str = "Signed in with ChatGPT, but token sharing is disabled. Sign in again and enable token sharing, or use another provider.";

pub(crate) struct Plan(Result<ChatGptSignIn, String>);

impl fmt::Debug for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Plan").finish_non_exhaustive()
    }
}

/// What chats of the account are started with, and how long that holds.
pub(crate) struct Ready {
    pub launch: Launch,
    pub lasts: Duration,
}

impl Plan {
    /// `folder` holds nothing but this account's sign-in.
    pub(crate) fn open(folder: &Path) -> Self {
        Self(ChatGptSignIn::open(folder).map_err(|error| {
            tracing::warn!(%error, "the ChatGPT sign-in of an account cannot be used");
            error.to_string()
        }))
    }

    fn accounts(&self) -> Result<(&ChatGptSignIn, Vec<ChatGptAccount>), String> {
        let sign_in = self.0.as_ref().map_err(Clone::clone)?;
        let accounts = sign_in.accounts().map_err(|error| error.to_string())?;
        Ok((sign_in, accounts))
    }

    fn current(&self) -> Result<Option<(&ChatGptSignIn, ChatGptAccount)>, String> {
        let (sign_in, accounts) = self.accounts()?;
        Ok(accounts
            .into_iter()
            .find(|account| account.signed_in)
            .map(|account| (sign_in, account)))
    }

    /// Shows who is signed in. `false` when Codex cannot be used yet.
    pub(crate) fn describe(&self, provider: &mut ServerProvider) -> bool {
        let signed_out = |provider: &mut ServerProvider, message: &str| {
            provider.auth = snapshot::auth(Auth::Unauthenticated);
            provider.message = Some(message.to_owned());
        };
        let account = match self.current() {
            Ok(Some((_, account))) => account,
            Ok(None) => {
                signed_out(provider, "Sign in with ChatGPT to use Codex.");
                return false;
            }
            Err(message) => {
                signed_out(provider, &message);
                return false;
            }
        };
        let email = account
            .email
            .map(|email| email.trim().to_owned())
            .filter(|email| !email.is_empty());
        if !account.plan_usage {
            signed_out(provider, NOT_SHARED);
            provider.auth.label = Some("ChatGPT".to_owned());
            provider.auth.email = email;
            return false;
        }
        provider.auth = ServerProviderAuth {
            subscription_sharing: Some(true),
            profile_id: Some(account.client_id),
            r#type: Some("chatgpt".to_owned()),
            label: Some("ChatGPT".to_owned()),
            email,
            ..snapshot::auth(Auth::Authenticated)
        };
        provider.usage_limits = Some(limits(&provider.checked_at));
        true
    }

    /// Gives Codex the token to spend the plan with.
    pub(crate) async fn ready(&self, mut launch: Launch) -> Result<Ready, Error> {
        // Codex's errors are the ones shown to the user.
        let failed = |message: String| Error::Request {
            method: "chatgpt".to_owned(),
            code: 0,
            message,
            data: None,
        };
        let Some((sign_in, account)) = self.current().map_err(failed)? else {
            return Err(failed(
                "Sign in with ChatGPT to use managed Codex.".to_owned(),
            ));
        };
        let (token, expires) = sign_in
            .access_token(&account.client_id)
            .await
            .map_err(|error| failed(error.to_string()))?;
        use_chatgpt_plan(&mut launch, &token);
        let left = expires
            .as_millisecond()
            .saturating_sub(snapshot::clock().epoch_millis());
        let left = Duration::from_millis(u64::try_from(left).unwrap_or(0));
        Ok(Ready {
            launch,
            lasts: left.saturating_sub(MARGIN),
        })
    }

    /// Prepares a sign-in: of the same account as last time, unless the user wants another one.
    pub(crate) async fn begin(&self, other: bool) -> Result<SignInAttempt, String> {
        let (sign_in, accounts) = self.accounts()?;
        let known = accounts
            .iter()
            .find(|account| account.signed_in)
            .or(accounts.last());
        let known = known
            .filter(|_| !other)
            .map(|account| account.client_id.as_str());
        sign_in
            .begin(known)
            .await
            .map_err(|error| error.to_string())
    }

    /// Waits for the browser. A new account takes the place of the one before.
    pub(crate) async fn finish(&self, attempt: SignInAttempt) -> Result<(), String> {
        let (sign_in, before) = self.accounts()?;
        let new = sign_in
            .finish(attempt)
            .await
            .map_err(|error| error.to_string())?;
        let mut others = before
            .into_iter()
            .filter(|account| account.signed_in && account.client_id != new.client_id)
            .peekable();
        if !new.plan_usage && others.peek().is_some() {
            sign_out(sign_in, &new).await?;
            return Err("Token sharing was not enabled for the new account. Your existing ChatGPT connection is unchanged.".to_owned());
        }
        for account in others {
            sign_out(sign_in, &account).await?;
        }
        if new.plan_usage {
            Ok(())
        } else {
            Err(NOT_SHARED.to_owned())
        }
    }

    /// Returns what the user reads afterwards.
    pub(crate) async fn sign_out(&self) -> Result<&'static str, String> {
        let (sign_in, accounts) = self.accounts()?;
        let mut confirmed = true;
        for account in accounts.iter().filter(|account| account.signed_in) {
            confirmed &= sign_out(sign_in, account).await?;
        }
        Ok(if confirmed {
            "Signed out of ChatGPT."
        } else {
            "Signed out locally. Remote revocation could not be confirmed. Disconnect the app in ChatGPT Settings."
        })
    }
}

async fn sign_out(sign_in: &ChatGptSignIn, account: &ChatGptAccount) -> Result<bool, String> {
    sign_in
        .sign_out(&account.client_id)
        .await
        .map_err(|error| error.to_string())
}

pub(crate) fn limits(checked_at: &str) -> ServerProviderUsageLimits {
    let message = "Vanish cannot show limits for ChatGPT connections. View your usage in ChatGPT, or use a Codex CLI subscription login to see limits here.";
    ServerProviderUsageLimits {
        external_usage: Some(ServerProviderUsageLimitsExternalUsage {
            label: "ChatGPT usage".to_owned(),
            url: "https://chatgpt.com/#settings/Usage".to_owned(),
        }),
        ..usage::unavailable(
            checked_at.to_owned(),
            usage::Unsupported,
            Some(message.to_owned()),
        )
    }
}

/// Leaves out what a ChatGPT connection does not offer.
pub(crate) fn without_unshared(provider: &mut ServerProvider) {
    for model in &mut provider.models {
        if let Some(options) = model
            .capabilities
            .as_mut()
            .and_then(|known| known.option_descriptors.as_mut())
        {
            options.retain(|option| match option {
                ProviderOptionDescriptor::Select(option) => option.id != "serviceTier",
                ProviderOptionDescriptor::Boolean(option) => option.id != "serviceTier",
            });
        }
    }
    provider
        .slash_commands
        .retain(|command| command.name != "feedback");
}
