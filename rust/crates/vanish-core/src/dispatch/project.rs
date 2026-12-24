//! Project commands: one at a time, each decided against every stored project.

use vanish_contracts::ProjectId;

use super::Dispatcher;
use crate::decide;
use crate::model::{
    CommandReceipt, Error, ProjectCommand, ProjectCommit, ReceiptStatus, Rejection,
};
use crate::store::reads;

fn replay(command: &ProjectCommand, receipt: CommandReceipt) -> Result<CommandReceipt, Error> {
    if receipt.status == ReceiptStatus::Rejected {
        return Err(Error::CommandPreviouslyRejected {
            command_id: command.command_id().clone(),
            command_type: command.type_name().to_owned(),
            detail: receipt
                .error
                .unwrap_or_else(|| "Previously rejected.".to_owned()),
        });
    }
    if receipt.project_id.as_ref() != Some(command.project_id())
        || receipt.command_type != command.type_name()
    {
        return Err(Error::Dispatch {
            command_id: command.command_id().clone(),
            command_type: command.type_name().to_owned(),
            cause: Some("Conflicting receipt is not this project's.".to_owned()),
        });
    }
    Ok(receipt)
}

impl Dispatcher {
    /// Decides and commits one project command.
    ///
    /// # Errors
    ///
    /// Why the command was refused, or could not be stored.
    pub async fn dispatch_project(&self, command: ProjectCommand) -> Result<CommandReceipt, Error> {
        let _projects = self.state.projects.lock().await;
        let env = self.env.clone();
        let decided = command.clone();
        let stored = self
            .env
            .store
            .transact(move |tx| {
                if let Some(receipt) = reads::receipt(tx.conn(), decided.command_id())? {
                    return replay(&decided, receipt);
                }
                let now = env.clock.now();
                let projects = reads::projects(tx.conn())?;
                let event =
                    decide::project::decide_project(&decided, &projects, now, env.ids.as_ref())?;
                let (receipt, _) = tx.commit_project(ProjectCommit {
                    command_id: decided.command_id().clone(),
                    project_id: decided.project_id().clone(),
                    command_type: decided.type_name().to_owned(),
                    accepted_at: now,
                    event,
                })?;
                Ok(receipt)
            })
            .await;
        let error = match stored {
            Ok(receipt) => return Ok(receipt),
            Err(error @ Error::CommandPreviouslyRejected { .. }) => return Err(error),
            Err(error) => error,
        };
        let project_id: &ProjectId = command.project_id();
        let rejection = Rejection {
            command_id: command.command_id().clone(),
            // A project's receipt is stored under its id (`Tx::reject_project`).
            thread_id: vanish_contracts::ThreadId::new(project_id.as_str()).map_err(|invalid| {
                Error::StoredRecord {
                    table: "receipt",
                    cause: invalid.to_string(),
                }
            })?,
            command_type: command.type_name().to_owned(),
            rejected_at: self.env.clock.now(),
            error: error.receipt_message(),
        };
        self.env
            .store
            .transact(move |tx| tx.reject_project(rejection))
            .await?;
        Err(error)
    }
}
