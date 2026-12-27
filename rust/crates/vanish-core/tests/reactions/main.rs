//! The reactions of the core: what follows by itself from what was stored, live and again from the
//! rows after a restart.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod continuation;
mod delegated;
mod edits;
mod idle;
mod limits;
mod modes;
mod server;
mod steers;
mod tasks;
