//! Which of a repository's hooks a command may start.

/// Which repository hooks git runs for a piece of work.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum HookPolicy {
    /// The repository's own.
    #[default]
    All,
    /// No hooks directory and no configured hook.
    None,
}
