//! The provider accounts of Vanish: which there are, how they are doing, how to sign in, which
//! models they offer, and how their programs are installed and updated. See README.md.

#![allow(
    clippy::result_large_err,
    reason = "ProviderSetupError is the error of the wire, and rare"
)]

pub mod adapters;
pub mod antigravity;
pub mod auth;
pub mod autoupdate;
pub mod claude;
pub mod codex;
pub mod compat;
mod confine;
pub mod env;
mod facts;
pub mod install;
pub mod instances;
pub mod maintenance;
pub mod models;
mod plan;
mod process;
#[cfg(test)]
mod recorded;
#[cfg(test)]
mod recorded_checks;
pub mod registry;
pub mod replay;
mod skills;
pub mod snapshot;
#[cfg(test)]
mod tests;
mod usage;
pub mod version;
pub mod view;

/// The first half of a hash, as text.
pub(crate) fn short_hash(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// An id nobody can guess, as text.
pub(crate) fn random_id() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// A pattern written in this crate.
macro_rules! pattern {
    ($name:ident, $pattern:literal) => {
        #[allow(clippy::expect_used, reason = "the pattern is a constant")]
        static $name: std::sync::LazyLock<regex_lite::Regex> =
            std::sync::LazyLock::new(|| regex_lite::Regex::new($pattern).expect("valid pattern"));
    };
}
pub(crate) use pattern as regex;
