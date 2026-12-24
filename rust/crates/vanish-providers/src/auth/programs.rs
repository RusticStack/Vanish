//! How each provider's program signs in and out. Replaces `ClaudeAuth.ts`, `CodexCliAuth.ts` and
//! `AntigravityAuth.ts`.

use std::path::Path;
use std::time::Duration;

use vanish_claude::auth::{self, Browser, SignInMethod};
use vanish_codex::{Codex, Error as CodexError, EventKind, Events, LoginFlow};
use vanish_contracts::{
    ProviderAuthInteraction as Interaction, ProviderAuthInteractionBrowser,
    ProviderAuthInteractionBrowserCallbackKind, ProviderAuthInteractionCredentials,
    ProviderAuthInteractionCredentialsFieldsItem, ProviderAuthInteractionDeviceCode,
    ProviderAuthMethod, ProviderAuthMethodType,
};

use super::{Answer, Context};
use crate::antigravity::AntigravityAccount;
use crate::claude::ClaudeAccount;
use crate::codex::CodexAccount;
use crate::plan::Plan;
use crate::registry::{Account, Kind};

const CODEX_SIGN_OUT_LIMIT: Duration = Duration::from_secs(30);
const CODEX_FAILED: &str = "Codex could not finish ChatGPT sign-in. Start again.";
const OTHER_ACCOUNT: &str = "chatgpt-change-account";
const MAX_LINK: usize = 16 * 1024;

fn method(
    id: &str,
    name: &str,
    description: Option<&str>,
    kind: ProviderAuthMethodType,
) -> ProviderAuthMethod {
    ProviderAuthMethod {
        id: id.to_owned(),
        account_email: None,
        can_remove: None,
        name: name.to_owned(),
        description: description.map(str::to_owned),
        r#type: kind,
    }
}

pub(super) fn methods(kind: &Kind) -> Option<Vec<ProviderAuthMethod>> {
    use ProviderAuthMethodType::{Agent, Credentials};
    match kind {
        Kind::Claude(_) => Some(vec![
            method(
                "claudeai",
                "Claude subscription",
                Some("Use a Claude Pro, Max, Team, or Enterprise plan."),
                Agent,
            ),
            method(
                "console",
                "Anthropic Console",
                Some("Use API usage billing from an Anthropic Console account."),
                Agent,
            ),
            method(
                "sso",
                "Single sign-on",
                Some("Use your organization's SSO."),
                Agent,
            ),
        ]),
        Kind::Codex(codex) if codex.plan().is_some() => Some(vec![
            method("chatgpt", "Sign in with ChatGPT", None, Agent),
            method(
                OTHER_ACCOUNT,
                "Use a different ChatGPT account",
                Some("Register a connection for another ChatGPT account."),
                Agent,
            ),
        ]),
        Kind::Codex(_) => Some(vec![
            method("chatgpt", "ChatGPT account", None, Agent),
            method("apiKey", "API key", None, Credentials),
        ]),
        Kind::Antigravity(_) | Kind::Replay(_) => None,
    }
}

pub(super) async fn sign_in(
    account: &Account,
    method: &str,
    context: &mut Context<'_>,
) -> Result<(), String> {
    if let Some(folder) = account.missing_folder().await {
        tokio::fs::create_dir_all(&folder).await.map_err(|error| {
            tracing::warn!(%error, folder = %folder.display(), "could not make an account's folder");
            format!("Could not create the folder {} of this account.", folder.display())
        })?;
    }
    match &account.kind {
        Kind::Claude(claude) => sign_in_claude(claude, method, context).await,
        Kind::Codex(codex) => sign_in_codex(codex, method, context).await,
        Kind::Antigravity(antigravity) => sign_in_antigravity(antigravity, context).await,
        Kind::Replay(_) => Err("This provider does not support sign-in in Vanish.".to_owned()),
    }
}

pub(super) async fn sign_out(account: &Account) -> Result<&'static str, String> {
    match &account.kind {
        Kind::Claude(claude) => {
            let result = auth::sign_out(&claude.executable(), claude.account()).await;
            result
                .map(|()| "Signed out of Claude Code.")
                .map_err(|error| error.to_string())
        }
        Kind::Codex(codex) => {
            if let Some(plan) = codex.plan() {
                return plan.sign_out().await;
            }
            let work = async {
                let (codex, _events) = open_codex(codex).await?;
                codex.logout().await.map_err(|error| {
                    tracing::warn!(%error, "codex could not sign out");
                    "Codex could not sign out. Try again.".to_owned()
                })
            };
            tokio::time::timeout(CODEX_SIGN_OUT_LIMIT, work)
                .await
                .unwrap_or_else(|_| Err("Codex did not finish signing out in time.".to_owned()))?;
            Ok("Signed out of Codex.")
        }
        Kind::Antigravity(antigravity) => {
            vanish_acp::logout(&antigravity.launch()?)
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "agy could not sign out");
                    "Antigravity sign-out failed. Try again.".to_owned()
                })?;
            antigravity.signed_out();
            Ok("Signed out of Google.")
        }
        Kind::Replay(_) => Err("This provider does not support sign-in in Vanish.".to_owned()),
    }
}

fn reply(answer: Answer, result: Result<(), String>) {
    // The client may have gone; the program has its answer.
    let _ = answer.reply.send(result);
}

/// `claude auth login` prints a link; its page shows a code that goes back to the program. The
/// program never opens a browser here, because the app opens the link where the user is.
async fn sign_in_claude(
    claude: &ClaudeAccount,
    method: &str,
    context: &mut Context<'_>,
) -> Result<(), String> {
    let method = match method {
        "console" => SignInMethod::Console,
        "sso" => SignInMethod::Sso,
        _ => SignInMethod::ClaudeAi,
    };
    let (program, account) = (claude.executable(), claude.account());
    let text = |error: auth::AuthError| {
        tracing::warn!(%error, "claude sign-in");
        error.to_string()
    };
    let mut login = auth::sign_in(&program, account, method, Browser::Elsewhere)
        .await
        .map_err(text)?;
    context.ask(Interaction::Browser(ProviderAuthInteractionBrowser {
        r#type: Default::default(),
        id: context.id.to_owned(),
        url: login.url().to_owned(),
        requires_consent: false,
        accepts_callback: Some(true),
        callback_kind: Some(ProviderAuthInteractionBrowserCallbackKind::Code),
    }));
    loop {
        tokio::select! {
            () = login.exited() => break,
            Some(answer) = context.answers.recv() => {
                let sent = login.submit(&answer.text).await.map_err(|error| error.to_string());
                if sent.is_ok() {
                    context.verifying();
                }
                reply(answer, sent);
            }
        }
    }
    context.verifying();
    login.finish(&program, account).await.map_err(text)
}

async fn open_codex(account: &CodexAccount) -> Result<(Codex, Events), String> {
    Codex::spawn(&account.launch(Path::new(&std::env::temp_dir())))
        .await
        .map_err(|error| {
            tracing::warn!(%error, "codex did not start for a sign-in");
            match error {
                CodexError::Spawn { .. } => {
                    "Codex is not installed. Install Codex, then sign in.".to_owned()
                }
                _ => "Could not start Codex. Try again.".to_owned(),
            }
        })
}

/// OpenAI's page returns to an address on this machine, so only a browser here can finish.
async fn sign_in_plan(plan: &Plan, method: &str, context: &Context<'_>) -> Result<(), String> {
    if !context.here {
        return Err("Sign in with ChatGPT in Vanish on the computer that runs the server. From here, use a provider account that signs in to Codex itself.".to_owned());
    }
    let attempt = plan.begin(method == OTHER_ACCOUNT).await?;
    context.ask(browser(attempt.url().to_owned()));
    let result = plan.finish(attempt).await;
    context.verifying();
    result
}

fn browser(url: String) -> Interaction {
    Interaction::Browser(ProviderAuthInteractionBrowser {
        r#type: Default::default(),
        id: "browser".to_owned(),
        url,
        requires_consent: false,
        accepts_callback: Some(false),
        callback_kind: None,
    })
}

async fn sign_in_codex(
    account: &CodexAccount,
    method: &str,
    context: &mut Context<'_>,
) -> Result<(), String> {
    if let Some(plan) = account.plan() {
        return sign_in_plan(plan, method, context).await;
    }
    let (codex, mut events) = open_codex(account).await?;
    if method == "apiKey" {
        codex_api_key(&codex, &mut events, context).await?;
    } else {
        codex_chatgpt(&codex, &mut events, context).await?;
    }
    context.verifying();
    let account = codex.account().await.map_err(|error| {
        tracing::warn!(%error, "codex did not confirm the sign-in");
        "Codex could not confirm the sign-in. Try again.".to_owned()
    })?;
    if account.account.is_none() {
        return Err("Codex did not report a signed-in account. Start again.".to_owned());
    }
    Ok(())
}

/// What the user reads when Codex refuses a sign-in. One cause they can change themselves.
fn codex_failure(message: &str) -> String {
    let lower = message.to_lowercase();
    if [
        "device code login is not enabled",
        "device code request failed with status 40",
        "refused device code",
    ]
    .iter()
    .any(|known| lower.contains(known))
    {
        return "ChatGPT refused device code sign-in. Turn on device code sign-in for Codex in ChatGPT security settings, or use an API key.".to_owned();
    }
    CODEX_FAILED.to_owned()
}

async fn codex_chatgpt(
    codex: &Codex,
    events: &mut Events,
    context: &Context<'_>,
) -> Result<(), String> {
    // Only a browser on this machine reaches the address Codex listens on.
    let flow = if context.here {
        LoginFlow::Browser
    } else {
        LoginFlow::DeviceCode
    };
    let failed = |error: CodexError| {
        tracing::warn!(%error, "codex sign-in");
        codex_failure(&error.to_string())
    };
    let login = codex.login(flow).await.map_err(failed)?;
    let web = login.url.len() <= MAX_LINK
        && url::Url::parse(&login.url).is_ok_and(|url| matches!(url.scheme(), "https" | "http"));
    if !web {
        return Err("Codex returned an invalid sign-in link.".to_owned());
    }
    context.ask(match &login.user_code {
        None => browser(login.url.clone()),
        Some(code) => {
            let code = code.trim();
            if code.is_empty() || code.len() > 256 {
                return Err("Codex returned an invalid device code.".to_owned());
            }
            Interaction::DeviceCode(ProviderAuthInteractionDeviceCode {
                r#type: Default::default(),
                id: "deviceCode".to_owned(),
                url: login.url.clone(),
                user_code: code.to_owned(),
            })
        }
    });
    while let Some(event) = events.next().await {
        if let EventKind::LoginCompleted {
            login_id,
            success,
            error,
        } = event.kind
            && login_id.as_deref() == Some(&login.login_id)
        {
            if success {
                return Ok(());
            }
            tracing::warn!(?error, "codex refused a sign-in");
            return Err(codex_failure(error.as_deref().unwrap_or_default()));
        }
    }
    Err("Codex stopped before sign-in finished. Start again.".to_owned())
}

async fn codex_api_key(
    codex: &Codex,
    events: &mut Events,
    context: &mut Context<'_>,
) -> Result<(), String> {
    context.ask(credentials("apiKey", "apiKey", "OpenAI API key", true));
    loop {
        tokio::select! {
            event = events.next() => if event.is_none() {
                return Err("Codex stopped before sign-in finished. Start again.".to_owned());
            },
            Some(answer) = context.answers.recv() => {
                let key = answer.text.trim().to_owned();
                if key.is_empty() {
                    reply(answer, Err("Enter an OpenAI API key.".to_owned()));
                    continue;
                }
                reply(answer, Ok(()));
                // Nothing of the error is kept: it could repeat the key.
                return codex
                    .login_with_api_key(&key)
                    .await
                    .map_err(|_| "Codex did not accept the API key.".to_owned());
            }
        }
    }
}

fn credentials(id: &str, field: &str, label: &str, secret: bool) -> Interaction {
    Interaction::Credentials(ProviderAuthInteractionCredentials {
        r#type: Default::default(),
        id: id.to_owned(),
        fields: vec![ProviderAuthInteractionCredentialsFieldsItem {
            name: field.to_owned(),
            label: label.to_owned(),
            secret,
        }],
    })
}

/// `agy acp --login` prints Google's link and takes the code its page shows. An account with a key
/// has nothing to ask; whether the key works shows when a session starts.
async fn sign_in_antigravity(
    account: &AntigravityAccount,
    context: &mut Context<'_>,
) -> Result<(), String> {
    if account.uses_google() {
        let failed = |error: vanish_acp::Error| {
            tracing::warn!(%error, "agy sign-in");
            match error {
                vanish_acp::Error::Invalid(_) => error.to_string(),
                vanish_acp::Error::Spawn { .. } => {
                    "Could not start Antigravity sign-in.".to_owned()
                }
                _ => "Antigravity could not finish Google sign-in. Start sign-in again.".to_owned(),
            }
        };
        let login = vanish_acp::Login::start(&account.launch()?)
            .await
            .map_err(failed)?;
        let asked = credentials(context.id, "code", "Code from the Antigravity page", false);
        context.ask_at(Some(login.url().to_owned()), asked);
        let code = loop {
            let Some(answer) = context.answers.recv().await else {
                return Err(super::NOT_ACTIVE.to_owned());
            };
            if login.accepts(&answer.text) {
                let code = answer.text.clone();
                reply(answer, Ok(()));
                break code;
            }
            let hint = "Paste the code from the Antigravity page, or that page's full URL.";
            reply(answer, Err(hint.to_owned()));
        };
        context.verifying();
        login.finish(&code).await.map_err(failed)?;
    }
    context.verifying();
    account.refresh_models().await.map_err(|error| {
        tracing::warn!(?error, "agy sign-in");
        if account.uses_google() {
            "Antigravity authenticated, but could not initialize a session or load models."
                .to_owned()
        } else {
            "Antigravity could not authenticate with the configured credentials.".to_owned()
        }
    })
}
