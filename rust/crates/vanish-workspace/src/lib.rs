//! Projects on disk for the Vanish server: finding, listing, searching, reading and
//! writing files, and serving them to clients. Calls block; run them off the async runtime.

pub mod assets;
pub mod attachments;
mod collate;
mod content;
mod dimensions;
pub mod entries;
pub mod favicon;
pub mod files;
pub mod folders;
pub mod git;
mod index;
pub mod known;
pub mod media;
pub mod paths;
pub mod project;
mod rank;
pub mod root;
pub mod serve;
pub mod signer;
pub mod types;
