//! The limits at a glance: a ring for each vendor, the short limit above and the week below.

use std::sync::Arc;

use vanish_contracts::{UsageLimitWindowKind as Kind, UsageProviderKind};

use super::limits::{Asked, LimitAccount, LimitWindow, limits};
use crate::ServerSnapshot;
use crate::panel::limits::{Tone, percent, tone};

/// Half of a ring: one limit.
#[derive(Debug, Clone, PartialEq)]
pub struct Half {
    /// Percent of the limit that is left.
    pub left: u8,
    pub tone: Tone,
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    pub provider: UsageProviderKind,
    /// The account, when the vendor has several.
    pub account: Option<String>,
    /// The limit of a few hours.
    pub short: Option<Half>,
    pub week: Option<Half>,
}

fn half(window: &LimitWindow) -> Half {
    let left = percent(100.0 - window.used_percent);
    Half {
        left,
        tone: tone(left),
        resets_at: window.resets_at,
    }
}

fn ring(provider: UsageProviderKind, account: &LimitAccount) -> Option<Ring> {
    let first = |counts: &dyn Fn(&LimitWindow) -> bool| {
        let mut windows = account.windows.iter();
        windows.find(|window| counts(window)).map(half)
    };
    let short = first(&|window| window.kind == Kind::Session);
    // Claude has weekly limits of single models too; only this one counts for all.
    let week = first(&|window| {
        window.kind == Kind::Weekly
            && (provider != UsageProviderKind::Claude || window.id == "seven_day")
    });
    (short.is_some() || week.is_some()).then_some(Ring {
        provider,
        account: None,
        short,
        week,
    })
}

/// What is left of the vendors' limits, as far as it is known. Of a vendor's accounts the one
/// that is closest to an end shows.
#[must_use]
pub fn rings(servers: &[Arc<ServerSnapshot>]) -> Vec<Ring> {
    let accounts = limits(servers, None, &Asked::default()).accounts;
    let of = |driver: &str, provider| {
        let own = accounts.iter().filter(|account| account.driver == driver);
        let known: Vec<_> = own
            .filter_map(|account| Some((account, ring(provider, account)?)))
            .collect();
        let several = known.len() > 1;
        let tightest = known.into_iter().min_by_key(|(_, ring)| {
            let halves = ring.short.iter().chain(&ring.week);
            halves.map(|half| half.left).min()
        });
        tightest.map(|(account, ring)| Ring {
            account: several.then(|| account.name.clone()),
            ..ring
        })
    };
    [
        of("codex", UsageProviderKind::Codex),
        of("claudeAgent", UsageProviderKind::Claude),
        of("antigravity", UsageProviderKind::Antigravity),
    ]
    .into_iter()
    .flatten()
    .collect()
}
