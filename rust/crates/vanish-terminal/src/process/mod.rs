//! Starting, watching and ending child processes and everything they start.

#[cfg(target_os = "linux")]
mod owned;
mod resolve;
mod run;
#[cfg(target_os = "linux")]
mod scope;
mod table;
mod tree;

#[cfg(target_os = "linux")]
pub use owned::{OwnedProcess, OwnedProcesses};
pub use resolve::find_program;
pub use run::{ChunkSink, OutputMode, RunError, RunInput, RunOutput, Stream, TimeoutBehavior, run};
#[cfg(target_os = "linux")]
pub use scope::{AgentScopes, WrapInput, Wrapped};
pub use table::{ProcessEntry, foreground_group, process_table};
pub use tree::{ProcessTree, TreeChild};
