//! Project commands (`ProjectCommands.ts`). Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::{ApplicationProjectEvent, DateTimeUtc};

use crate::model::{Error, IdSource, ProjectCommand, ProjectRecord};

/// The one event a project command writes. `projects` is every stored project.
pub fn decide_project(
    command: &ProjectCommand,
    projects: &[ProjectRecord],
    now: DateTimeUtc,
    ids: &dyn IdSource,
) -> Result<ApplicationProjectEvent, Error> {
    todo!("package C")
}
