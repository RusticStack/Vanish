//! A send can outlive its window, the connection and this run of the app.

use vanish_client::composer::{Destination, PendingSend};

use super::client;
use super::state::{Local, Shared};
use super::types::{ComposerMessage, ComposerModelSelection, ComposerRecovery};

impl Local {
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
    ) -> Result<String, String> {
        let thread = self.chat_to_be().thread;
        let pending = {
            let local = self.local.borrow();
            let mut files = Vec::with_capacity(message.attachments.len());
            for id in &message.attachments {
                let file = local
                    .items
                    .iter()
                    .find(|item| item.id.as_ref() == id.as_str())
                    .and_then(|item| item.prepared.as_ref())
                    .ok_or("An attachment is no longer ready. Check the message and try again.")?;
                files.push(file.id.clone());
            }
            let mut pending = PendingSend {
                id: message.id,
                text: message.text,
                contexts: message.contexts,
                files,
                destinations: Vec::new(),
                restored: false,
            };
            pending.plan(
                local.pending.as_ref(),
                &thread,
                models.into_iter().map(Into::into).collect(),
            );
            pending
        };
        let id = pending.id.clone();
        self.stage_pending(pending).await?;
        Ok(id)
    }

    pub fn destinations(&self, message: &ComposerMessage) -> Result<Vec<Destination>, String> {
        let local = self.local.borrow();
        let pending = local
            .pending
            .as_ref()
            .filter(|pending| {
                pending.id == message.id
                    && pending.text == message.text
                    && pending.contexts == message.contexts
            })
            .ok_or("The message changed. Check it and send again.")?;
        Ok(pending.destinations.clone())
    }

    pub async fn recover(&self) -> Result<Option<ComposerRecovery>, String> {
        let Some(mut pending) = self.local.borrow().pending.clone() else {
            return Ok(None);
        };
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
                    .any(|item| item.prepared.as_ref().is_some_and(|file| file.id == *id))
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
