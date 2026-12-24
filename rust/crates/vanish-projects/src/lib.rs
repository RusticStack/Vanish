//! Projects: adding, changing, removing and cloning them, and moving threads between them
//! (`ProjectService.ts`, `ProjectMutation.ts`, `worktreeContainer.ts`,
//! `ThreadWorkspaceService.ts`). See README.md.

mod clone;
mod container;
mod error;
mod host;
mod locks;
mod managed;
mod mutate;
mod projects;
mod rows;
mod settings;
mod sync;
mod tracked;
mod workspaces;

pub use error::{Operation, ProjectError, WorkspaceError, managed_failure};
pub use host::{Commands, Enrichment, Host, ProjectSettings};
pub use projects::{Deps, Projects, new_project, project_change};
pub use workspaces::Workspaces;
