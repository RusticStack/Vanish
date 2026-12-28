//! A send can outlive its window, the connection and this run of the app.

use vanish_client::composer::{Destination, PendingSend};

use super::state::Shared;
use super::types::{ComposerMessage, ComposerModelSelection, ComposerRecovery};
use super::{client, told};

impl Shared {
    /// Do not retire a field until its message, files and every destination are on disk.
    pub async fn stage(
        &self,
        message: ComposerMessage,
        models: Vec<ComposerModelSelection>,
    ) -> Result<String, String> {
        let thread = self.chat_to_be().thread;
        let id = {
            let mut local = self.local.borrow_mut();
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
            let id = pending.id.clone();
            local.pending = Some(pending);
            id
        };
        told(self.persist()?.await)?;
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

    pub fn recover(&self) -> Result<Option<ComposerRecovery>, String> {
        let Some(mut pending) = self.local.borrow().pending.clone() else {
            return Ok(None);
        };
        let client = client()?;
        pending.reconcile(&client, &self.target.server, self.target.thread.is_none());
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
        if arrived {
            self.local.borrow_mut().pending = None;
            self.confirmed(&pending.files);
            if self.target.thread.is_none() {
                self.forget_choices();
            }
        } else {
            self.local.borrow_mut().pending = Some(pending.clone());
            self.keep();
        }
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

    pub fn restored(&self, id: &str) {
        if let Some(pending) = &mut self.local.borrow_mut().pending
            && pending.id == id
        {
            pending.restored = true;
        }
        self.keep();
    }
}
