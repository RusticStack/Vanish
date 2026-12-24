//! What the queue of delegated turns must know about the accounts.

use tokio::sync::watch;
use vanish_contracts::DateTimeUtc;
use vanish_core::effects::launches::{AccountFacts, Accounts, UsageReport};

use crate::registry::Providers;

impl Accounts for Providers {
    fn list(&self) -> Vec<AccountFacts> {
        let accounts = self.accounts();
        let facts = |provider: &vanish_contracts::ServerProvider| {
            let account = accounts
                .iter()
                .find(|account| *account.id() == provider.instance_id);
            let (login_checked_at, usage) = match account {
                Some(account) => account.live().facts(provider),
                None => (None, Vec::new()),
            };
            let time = login_checked_at.as_deref().unwrap_or(&provider.checked_at);
            AccountFacts {
                sign_in: account.map(|account| account.sign_in_key()),
                // Nothing checks an account this server cannot use, or one that is turned off.
                checked: account.is_none_or(|account| !account.enabled() || account.is_checked()),
                login_checked_at: DateTimeUtc::parse(time).unwrap_or_default(),
                usage: usage
                    .into_iter()
                    .map(|(limits, partial)| UsageReport { limits, partial })
                    .collect(),
                provider: provider.clone(),
            }
        };
        self.snapshots().iter().map(facts).collect()
    }

    fn changes(&self) -> watch::Receiver<()> {
        self.0.facts.subscribe()
    }
}
