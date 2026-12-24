//! `projects.mutate`.

use vanish_contracts::{Project, ProjectMutation, ProjectMutationError};
use vanish_github::clone::CloneTracker;

use crate::projects::{Projects, to_the_end};

impl Projects {
    /// Creates, changes or deletes a project as a client asks.
    ///
    /// # Errors
    /// The answer of `projects.mutate`, which names the rule that was broken.
    pub async fn mutate(
        &self,
        mutation: ProjectMutation,
        clones: &CloneTracker,
    ) -> Result<Project, ProjectMutationError> {
        let (command_id, result) = match mutation {
            ProjectMutation::ProjectCreate(input) => {
                (input.command_id.clone(), self.create(*input).await)
            }
            ProjectMutation::ProjectUpdate(input) => {
                (input.command_id.clone(), self.update(*input).await)
            }
            ProjectMutation::ProjectDelete(input) => {
                let (this, clones) = (self.clone(), clones.clone());
                let (command_id, project_id) = (input.command_id.clone(), input.project_id.clone());
                let deleted = to_the_end(async move {
                    let project = this.delete(input).await?;
                    clones.discard(project_id.as_str()).await;
                    Ok(project)
                });
                (command_id, deleted.await)
            }
        };
        result.map_err(|error| error.for_mutation(command_id))
    }
}
