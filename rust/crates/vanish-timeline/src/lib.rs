//! The rows a chat view shows, computed from a chat's recorded items.

#[macro_use]
mod re;
mod entry;
mod folds;
mod input;
mod item;
mod message;
mod paths;
mod retained;
mod row;
mod rows;
mod state;
mod subagent;
mod summary;
mod text;
mod thought;
mod time;
mod timeline;
mod tool;
mod work;

pub use input::*;
pub use retained::{is_interim, is_substantive};
pub use row::*;
pub use state::{BackgroundKind, BackgroundTask, RepositoryChanges, TaskList, TurnDiff, Working};
pub use time::format_duration;
pub use timeline::{Batch, FoldRef, RewindFiles, RewindTarget, Timeline, TimelineError, Update};
pub use tool::command::display_text as command_text;
