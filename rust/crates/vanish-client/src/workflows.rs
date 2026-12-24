//! What the Workflows page shows: the list of runs and open questions, and one run as a story.
//!
//! [`Board`] is a server's list, kept by the updates of `workflows.subscribe`. [`Story`] tells one
//! run out of its `workflows.get`. Neither knows a screen, a connection or the current time: what
//! still runs has a start and no end.

mod board;
mod story;
#[cfg(test)]
mod tests;
mod words;

pub use board::{Board, Facts, Filter, Item, Kind, OTHER_KIND, PAUSED_KIND, Row, Scope};
pub use story::{
    Answer, Card, CardKind, Evidence, Line, LineKind, LineTone, Pause, Reference, ReferenceMark,
    RunHead, Step, Story,
};
pub use words::{Agent, Choice, Fact, Link, Question, Tone, preview};
