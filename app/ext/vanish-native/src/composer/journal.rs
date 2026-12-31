//! A send can outlive its window, the connection and this run of the app.

use vanish_client::Delivery;
use vanish_client::composer::{PendingSend, SendIntent, SendTiming};

use super::attachments::Stage;
use super::client;
use super::state::{Local, Shared};
use super::types::{
    ComposerDelivery, ComposerGroup, ComposerMessage, ComposerModelSelection, ComposerRecovery,
};

impl Local {
    pub(super) fn finished_input(&mut self, id: &str) {
        if let Some(pending) = &mut self.pending {
            pending.preparing.retain(|input| input.id != id);
        }
    }

    /// Once the field was restored, even a file in the old message may belong to a new draft.
    pub(super) fn take_restored_receipt(
        &mut self,
        id: &str,
        unchanged: bool,
    ) -> Option<Vec<String>> {
        let pending = self.pending.take_if(|pending| {
            pending.id == id && pending.restored && pending.destinations.is_empty()
        })?;
        let same_files = self.items.len() == pending.files.len()
            && self
                .items
                .iter()
                .zip(&pending.files)
                .all(|(item, id)| item.prepared.as_ref().is_some_and(|file| file.id == *id));
        (unchanged && self.leaving.is_empty() && same_files).then_some(pending.files)
    }
}

impl Shared {
    /// Do not retire a field until its message, files and every destination are on disk.
    pub async fn stage(
        &self,
        message: ComposerMessage,
        models: Vec<ComposerModelSelection>,
        deferred: bool,
    ) -> Result<String, String> {
        let thread = self.chat_to_be().thread;
        let (mut pending, inputs) = {
            let local = self.local.borrow();
            if !local
                .items
                .iter()
                .map(|item| &*item.id)
                .eq(message.attachments.iter().map(String::as_str))
            {
                return Err("The attachments changed. Check them and send again.".into());
            }
            let files = local
                .items
                .iter()
                .map(|item| item.selection_id(deferred).map(str::to_owned))
                .collect::<Result<Vec<_>, _>>()?;
            let inputs = local
                .items
                .iter()
                .filter_map(|item| match &item.stage {
                    Stage::Preparing(input) => Some(input.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let models = models.into_iter().map(Into::into).collect::<Vec<_>>();
            let intent = SendIntent {
                server: self.target.server.to_string(),
                thread: self.target.thread.as_deref().map(str::to_owned),
                project: self.target.project.as_deref().map(str::to_owned),
                selection: message.selection.map(Into::into),
                runtime_mode: message.runtime_mode.into(),
                interaction_mode: message.interaction_mode.into(),
                delivery: match message.delivery {
                    ComposerDelivery::Auto => Delivery::Auto,
                    ComposerDelivery::Queue => Delivery::Queue,
                    ComposerDelivery::Steer => Delivery::Steer,
                },
                fresh_context: message.fresh_context,
                compact_first: message.compact_first,
                workspace: super::workspace(message.workspace),
                group: message.group.map(ComposerGroup::chosen).transpose()?,
                timing: if deferred {
                    SendTiming::Waiting {
                        modes_known: message.was_away,
                    }
                } else {
                    SendTiming::Now
                },
            };
            let mut pending = PendingSend {
                id: vanish_client::new_id().to_string(),
                text: message.text,
                contexts: message.contexts,
                files,
                preparing: vec![],
                destinations: Vec::new(),
                intent: Some(intent),
                restored: deferred,
            };
            if let Some(resume) = message.resume {
                let previous = local
                    .pending
                    .as_ref()
                    .ok_or("Check the changed draft before sending it again")?;
                pending.resume(previous, &resume, &models)?;
            } else {
                pending.plan(local.pending.as_ref(), &thread, models);
            }
            (pending, inputs)
        };
        if !inputs.is_empty() {
            let reply =
                vanish_client::composer::save_inputs(&*client()?, super::files_folder()?, inputs);
            pending.preparing = super::told(reply.await)?;
            let local = self.local.borrow();
            if !local
                .items
                .iter()
                .map(|item| item.selection_id(true))
                .eq(pending.files.iter().map(|id| Ok(id.as_str())))
            {
                return Err("The attachments changed. Check them and send again.".into());
            }
        }
        let id = pending.id.clone();
        self.stage_pending(pending).await?;
        Ok(id)
    }

    pub fn staged(&self, id: &str) -> Result<(PendingSend, Vec<String>), String> {
        let local = self.local.borrow();
        let pending = local
            .pending
            .as_ref()
            .filter(|pending| {
                pending.id == id
                    && pending
                        .intent
                        .as_ref()
                        .is_some_and(|intent| !matches!(intent.timing, SendTiming::Waiting { .. }))
                    && local
                        .items
                        .iter()
                        .map(|item| item.prepared.as_ref().map(|file| &file.id))
                        .eq(pending.files.iter().map(Some))
            })
            .ok_or("The message changed. Check it and send again.")?;
        Ok((
            pending.clone(),
            local.items.iter().map(|item| item.id.to_string()).collect(),
        ))
    }

    pub async fn recover(&self) -> Result<Option<ComposerRecovery>, String> {
        let Some(mut pending) = self.local.borrow().pending.clone() else {
            return Ok(None);
        };
        // Discard and set-aside move the attempt with the draft, without changing its destination.
        if pending.intent.as_ref().is_some_and(|intent| {
            intent.server != self.target.server.as_str()
                || intent.thread.as_deref() != self.target.thread.as_deref()
                || intent.project.as_deref() != self.target.project.as_deref()
        }) {
            return Ok(None);
        }
        let client = client()?;
        pending.reconcile(&client, &self.target.server, self.target.thread.is_none());
        drop(client);
        let arrived = pending.destinations.is_empty();
        let missing_files = {
            let local = self.local.borrow();
            pending.files.iter().any(|id| {
                !local
                    .items
                    .iter()
                    .any(|item| item.selection_id(true).is_ok_and(|own| own == id))
            })
        };
        // A restored field is still editable while the shell reads its text and comments.
        // Wait for that read before deciding whether its files can be retired.
        if arrived && !pending.restored {
            self.local.borrow_mut().pending = None;
            self.retire_message(&pending.files);
        } else {
            self.local.borrow_mut().pending = Some(pending.clone());
        }
        // A failed local receipt must never turn a confirmed send into a failed send.
        // The journal keeps that revision dirty and offers a retry in the shell.
        let _ = self.persist().await;
        Ok(Some(ComposerRecovery {
            id: pending.id,
            text: pending.text,
            contexts: pending.contexts,
            models: pending
                .destinations
                .into_iter()
                .filter_map(|to| to.model)
                .map(Into::into)
                .collect(),
            restored: pending.restored,
            arrived,
            missing_files,
            deferred: pending
                .intent
                .as_ref()
                .is_some_and(|intent| matches!(intent.timing, SendTiming::Waiting { .. })),
            fresh_context: pending.intent.is_some_and(|intent| intent.fresh_context),
        }))
    }

    fn retire_message(&self, files: &[String]) {
        self.confirmed(files);
        if self.target.thread.is_none() {
            self.forget_choices();
        }
    }

    pub fn finish_recovery(&self, id: &str, unchanged: bool) -> bool {
        let files = self.local.borrow_mut().take_restored_receipt(id, unchanged);
        if let Some(files) = files {
            self.retire_message(&files);
            true
        } else {
            self.keep();
            false
        }
    }

    pub async fn restored(&self, id: &str) -> Result<(), String> {
        if let Some(pending) = &mut self.local.borrow_mut().pending
            && pending.id == id
        {
            pending.restored = true;
        }
        self.persist().await
    }
}
