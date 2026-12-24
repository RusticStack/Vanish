//! What the Git controls know, without a screen: which action a folder offers and why another
//! is off, which branches a picker lists and where one is checked out, what a running action
//! says, how a new worktree is coming along. Everything here is plain state; the binding asks
//! the servers and hands in their answers.

pub mod actions;
pub mod branches;
pub mod progress;
pub mod repositories;
pub mod selection;
pub mod setup;
pub mod status;
pub mod wire;
pub mod worktree;
