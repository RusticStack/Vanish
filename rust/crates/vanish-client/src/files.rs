//! What the files panel, the diff panel and the Git controls know, without a screen: which
//! rows a tree shows, what a file's edits still have to be written, which patch a diff
//! view draws. Everything here is plain state; the binding asks the servers and hands in
//! their answers.

pub mod archive;
pub mod database;
pub mod diagram;
pub mod diff;
pub mod document;
pub mod kind;
pub mod links;
pub mod notebook;
pub mod order;
pub mod patch;
pub mod paths;
pub mod picture;
pub mod search;
pub mod table;
pub mod text;
pub mod tree;
pub mod viewer;
pub mod wire;
