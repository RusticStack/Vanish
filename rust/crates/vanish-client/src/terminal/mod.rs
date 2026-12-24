//! Terminals: what their programs print, kept as rows, and what the reader types into them.
//!
//! [`Screen`] is one terminal's contents, without a window or a server; [`Terminal`] keeps one up
//! from a server's output and sends what is typed.

mod find;
mod frame;
mod history;
mod keys;
mod links;
mod program;
mod row;
mod screen;
mod session;
#[cfg(test)]
mod tests;
mod wire;

pub use frame::{Cursor, CursorShape, Frame, FrameRow, Look, Rgb, Run, Theme, Underline};
pub use keys::{
    KeyBytes, MouseAction, MouseButton, MouseEvent, bindings, mouse, paste, wheel_arrows,
};
pub use links::LinkHit;
pub use screen::{FindState, Grain, Modes, MouseReports, Screen, Size};
pub use session::{Terminal, TerminalSpec, TerminalState, TerminalStatus};
pub(crate) use wire::{Printer, start_printer};
