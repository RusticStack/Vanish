//! Thread creation and thread metadata: archive, delete, pins, tags, links, modes, pull requests, watches, workspace moves. Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use super::PlanBuilder;
use crate::model::{Command, Error};

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    todo!("package C")
}
