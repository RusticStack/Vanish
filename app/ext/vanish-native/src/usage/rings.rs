//! The limits at a glance, for the Usage button.

use nsh_core::prelude::*;
use vanish_client::panel::limits::Tone;
use vanish_client::usage as told;

use super::shown::UsageProvider;
use crate::live::LiveValue;
use crate::thread_panel::LimitTone;

/// One limit of a ring.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct LimitRingHalf {
    /// Percent of the limit that is left.
    pub left: u32,
    /// How close to its end it is; null while it is not.
    pub tone: Option<LimitTone>,
    /// When it starts over.
    pub resets_at: Option<f64>,
}

impl From<told::Half> for LimitRingHalf {
    fn from(half: told::Half) -> Self {
        Self {
            left: half.left.into(),
            tone: match half.tone {
                Tone::Plain => None,
                Tone::Warning => Some(LimitTone::Warning),
                Tone::Error => Some(LimitTone::Error),
            },
            resets_at: half.resets_at.map(|at| at as f64),
        }
    }
}

/// The limits of a vendor's account.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct LimitRing {
    /// The vendor's program.
    pub provider: UsageProvider,
    /// The account, when the vendor has several.
    pub account: Option<String>,
    /// The limit of a few hours.
    pub short: Option<LimitRingHalf>,
    /// The limit of the week.
    pub week: Option<LimitRingHalf>,
}

impl From<told::Ring> for LimitRing {
    fn from(ring: told::Ring) -> Self {
        Self {
            provider: ring.provider.into(),
            account: ring.account,
            short: ring.short.map(Into::into),
            week: ring.week.map(Into::into),
        }
    }
}

/// A ring for each vendor whose limits are known. Nobody is asked for them.
#[class]
pub struct LimitRings(LiveValue<Vec<LimitRing>>);

#[class]
impl LimitRings {
    /// Follows what the servers know.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(LiveValue::new(
            |changes| changes.server_list || changes.servers.values().any(|server| server.config),
            |client| {
                let rings = told::rings(&client.servers()).into_iter();
                rings.map(Into::into).collect()
            },
        ))
    }

    /// The rings.
    pub fn now(&self) -> Vec<LimitRing> {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(rings)] listener: Callback<Vec<LimitRing>>) -> Stop {
        self.0.on_change(listener)
    }
}
