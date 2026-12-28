//! Starting, watching and ending child processes and everything they start.

mod resolve;
mod run;
#[cfg(target_os = "linux")]
mod scope;
mod table;
mod tree;

pub use resolve::find_program;
pub use run::{OutputMode, RunError, RunInput, RunOutput, Stream, TimeoutBehavior, run, run_until};
#[cfg(target_os = "linux")]
pub use scope::{AgentScopes, ControlGroup, ControlGroups, WrapInput, Wrapped};
pub use table::{ProcessEntry, foreground_group, process_table};
pub use tree::{Branch, Members, OwnedChild, ProcessTree, TreeChild};
