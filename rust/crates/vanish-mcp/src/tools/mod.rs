//! What each tool does. One arm per tool of `tools.json`; a test keeps the two together.

mod read;
mod tasks;
mod threads;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::caller::Call;
use crate::error::{Failure, ToolError};

fn answer(result: impl Serialize) -> Result<Value, ToolError> {
    serde_json::to_value(result).map_err(|error| Failure::internal(&error).into())
}

impl Call<'_> {
    pub(crate) async fn run(&self, input: Map<String, Value>) -> Result<Value, ToolError> {
        match self.tool.name.as_str() {
            "orchestrator_capabilities" => answer(self.capabilities(self.input(input)?).await?),
            "delegate_task" => answer(self.delegate_task(self.input(input)?).await?),
            "task_status" => answer(self.task_status(self.input(input)?).await?),
            "task_cancel" => answer(self.cancel_task(self.input(input)?).await?),
            "create_threads" => answer(self.create_threads(self.input(input)?).await?),
            "vanish_workflow_stop" => self.stop_workflow(self.input(input)?).await,
            "vanish_background_wait" => self.background_wait(self.input(input)?).await,
            "vanish_submit_output" => self.submit_output(self.input(input)?).await,
            "send_to_user" => self.send_to_user(self.input(input)?).await,
            "vanish_thread_read" => answer(self.read_thread(self.input(input)?).await?),
            "vanish_thread_update" => answer(self.update_thread(self.input(input)?).await?),
            "vanish_thread_send" => answer(self.send_message(self.input(input)?).await?),
            "vanish_thread_wait" => answer(self.wait_for_thread(self.input(input)?).await?),
            "vanish_thread_interrupt" => answer(self.interrupt_thread(self.input(input)?).await?),
            "vanish_thread_organize" => self.organize_thread(self.input(input)?).await,
            "vanish_thread_group" => self.group_thread(self.input(input)?).await,
            "vanish_thread_configure" => self.configure_thread(self.input(input)?).await,
            "vanish_thread_transfer" => self.transfer_thread(self.input(input)?).await,
            "vanish_pending_request" => self.pending_request(self.input(input)?).await,
            "vanish_queue" => self.queue(self.input(input)?).await,
            name => Err(ToolError::Arguments(format!("Tool '{name}' not found"))),
        }
    }
}
