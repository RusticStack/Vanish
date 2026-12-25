//! Project scripts that run in a terminal when a worktree is made or a chat settles, and the
//! progress of a worktree's setup as clients see it.

mod output;
mod project;
mod run;
mod shell;
mod text;
mod tracker;

pub use output::{Finished, LineSink};
pub use project::{is_fenced, resolve_scripts};
pub use run::{
    CommandWritten, Completion, MayWrite, Observe, Outcome, Run, SetupError, SetupScripts, Started,
    Trigger,
};
pub use tracker::{Begin, End, Updates, WorkspaceHold, WorkspaceRetry, WorktreeSetups};

/// 16 random bytes as hexadecimal digits.
fn random_hex() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
