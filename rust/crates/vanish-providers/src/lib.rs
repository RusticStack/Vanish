//! The provider accounts of Vanish: which there are, how they are doing, how to sign in, which
//! models they offer, and how their programs are installed and updated. See README.md.

pub mod claude;
pub mod codex;
pub mod compat;
pub mod env;
pub mod instances;
pub mod models;
mod process;
#[cfg(test)]
mod recorded;
#[cfg(test)]
mod recorded_checks;
mod skills;
pub mod snapshot;
mod usage;
pub mod version;

/// A pattern written in this crate.
macro_rules! pattern {
    ($name:ident, $pattern:literal) => {
        #[expect(clippy::expect_used, reason = "the pattern is a constant")]
        static $name: std::sync::LazyLock<regex_lite::Regex> =
            std::sync::LazyLock::new(|| regex_lite::Regex::new($pattern).expect("valid pattern"));
    };
}
pub(crate) use pattern as regex;
