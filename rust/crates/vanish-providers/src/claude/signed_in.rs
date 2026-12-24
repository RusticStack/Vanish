//! Who is signed in, in the words of the app.

use serde_json::Value;
use url::Url;
use vanish_contracts::{ServerProviderAuth, ServerProviderAuthStatus as Auth};

use crate::snapshot;

fn text<'a>(account: &'a Value, name: &str) -> Option<&'a str> {
    account[name].as_str().filter(|text| !text.is_empty())
}

pub(super) fn email(account: &Value) -> Option<String> {
    text(account, "email").map(str::to_owned)
}

/// Another backend than Anthropic's: a cloud, with its own sign-in.
fn cloud(account: &Value) -> Option<&str> {
    account["apiProvider"]
        .as_str()
        .filter(|provider| *provider != "firstParty")
}

fn has_key(account: &Value) -> bool {
    text(account, "apiKeySource").is_some_and(|source| source != "none")
}

/// Only `tokenSource: none` says that nobody is signed in, and a key can still be set.
pub(super) fn is_signed_out(account: &Value) -> bool {
    cloud(account).is_none()
        && account["tokenSource"] == "none"
        && !has_key(account)
        && text(account, "email").is_none()
        && text(account, "subscriptionType").is_none()
}

fn is_gap(c: char) -> bool {
    c.is_whitespace() || c == '_' || c == '-'
}

fn joined(text: &str) -> String {
    text.to_lowercase().split(is_gap).collect()
}

fn titled(text: &str) -> String {
    text.split(is_gap)
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut letters = word.chars();
            let first: String = letters
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .collect();
            first + &letters.as_str().to_lowercase()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn plan_label(plan: &str) -> String {
    let name = match joined(plan).as_str() {
        "max" | "maxplan" | "max5" | "claudemaxsubscription" | "claudemax5xsubscription" => "Max",
        "max20" | "claudemax20xsubscription" => "Ultra",
        "enterprise" | "claudeenterprisesubscription" => "Enterprise",
        "team" | "claudeteamsubscription" => "Team",
        "pro" | "claudeprosubscription" => "Pro",
        "free" | "claudefreesubscription" => "Free",
        _ => &titled(plan),
    };
    let start = if joined(name).starts_with("claude") {
        ""
    } else {
        "Claude "
    };
    let end = if joined(name).ends_with("subscription") {
        ""
    } else {
        " Subscription"
    };
    format!("{start}{name}{end}")
}

/// What to show about a sign-in. A custom address says more than the key that is sent there.
pub(super) fn describe(account: &Value, endpoint: Option<&Url>) -> ServerProviderAuth {
    let token = account["tokenSource"].as_str().map(joined);
    let by_key = has_key(account)
        || matches!(
            token.as_deref(),
            Some("apikey" | "anthropicapikey" | "anthropicauthtoken")
        );
    let plan = text(account, "subscriptionType");
    let known = match (cloud(account), plan) {
        (Some("bedrock"), _) => Some(("bedrock", "Amazon Bedrock".to_owned())),
        (Some(_), _) => Some(("cloudProvider", "Cloud provider".to_owned())),
        (None, _) if endpoint.is_some() => {
            Some(("customEndpoint", "Custom API endpoint".to_owned()))
        }
        (None, _) if by_key => Some(("apiKey", "Claude API Key".to_owned())),
        (None, Some(plan)) => Some((plan, plan_label(plan))),
        (None, None) => None,
    };
    ServerProviderAuth {
        r#type: known.as_ref().map(|(kind, _)| (*kind).to_owned()),
        endpoint: endpoint
            .filter(|_| cloud(account).is_none())
            .map(|url| url.origin().ascii_serialization()),
        label: known.map(|(_, label)| label),
        email: email(account),
        ..snapshot::auth(Auth::Authenticated)
    }
}
