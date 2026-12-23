//! Projects on disk for the Vanish server: finding, listing, searching, reading and
//! writing files, and serving them to clients. Calls block; run them off the async runtime.

pub mod assets;
pub mod attachments;
mod blocking;
mod collate;
mod content;
mod dimensions;
pub mod entries;
pub mod favicon;
pub mod files;
pub mod folders;
pub mod git;
mod gitfacts;
mod grams;
pub mod identity;
mod index;
pub mod known;
pub mod lease;
pub mod managed;
pub mod media;
pub mod paths;
pub mod project;
mod rank;
pub mod restore;
pub mod root;
pub mod serve;
pub mod signer;
pub mod taskfolders;
pub mod types;
