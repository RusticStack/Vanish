//! The browser that a chat shares with its agents, as its viewer sees it: a tab's pictures, who
//! may use the page, and the user's mouse and keys on their way to it.
//!
//! The page lives in the server's browser. Nothing is sent while a tab is not shown.

mod decode;
mod input;
mod note;
mod servers;
mod stream;
mod tab;
pub mod tabs;
mod transfer;
mod visits;

pub use decode::Picture;
pub use input::{Button, Hand, HeldKey, KeyPress, Modifiers, Point, Shown};
pub(crate) use note::NOTE_DETAILS;
pub use note::{note_details, note_summary};
pub use servers::{LocalServer, local_servers};
pub use tab::{BrowserTab, Chooser, Link, TabEvent, TabState};
pub use vanish_preview_wire::{address, stream as wire, viewport};
pub use visits::{Visit, visit};
