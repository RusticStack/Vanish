//! Context handoff (`ContextHandoffService.ts`) and thread handoff updates. Package D.
// Signatures from package 0. Package D implements them and removes this line.
#![allow(unused_variables, dead_code)]

use super::PlanBuilder;
use crate::model::{Command, Error};

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    todo!("package D")
}
