//! The sidebar: which chats show, where, and what each of them says.
//!
//! Everything here is a function of the [snapshots](crate::ServerSnapshot) and of what the screen
//! chose. There is no state and no clock: the time comes in, and [`List::changes_at`] says when
//! time alone changes the list.

mod act;
mod collate;
mod details;
pub mod drop;
pub mod groups;
mod list;
mod menu;
mod model;
mod model_name;
mod order_key;
mod parking;
mod pins;
mod projects;
mod pull_requests;
#[cfg(test)]
mod sample;
pub mod search;
mod sections;
pub mod snooze;
mod sort;
mod status;
mod thread;
mod world;

pub use act::{Act, Commands, Plan, act};
pub use details::{Agent, Details, LinkedPullRequest, Problem, details};
pub use list::build;
pub use menu::{GroupChoice, Menu, Single, can_change_folder, is_scratch, menu};
pub use model::*;
pub(crate) use model_name::{model_name, model_name_from_slug};
pub use parking::{after_parking, after_sending};
pub use pins::pin;
pub use projects::{Favicon, NO_PROJECT, ProjectEntry, ProjectMember, entry_of, projects};
pub use pull_requests::{
    Checks as PullRequestChecks, ListedPullRequest, ThreadPullRequest, pull_request, pull_requests,
};
pub(crate) use pull_requests::{Key as PullRequestKey, is_about};
pub use world::is_hidden;
