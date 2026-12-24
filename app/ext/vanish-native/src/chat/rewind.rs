//! Going back to before a message, which returns to the composer with all it carried.

use std::path::PathBuf;

use nsh_core::prelude::*;
use vanish_client::composer::{self as logic, FileKind, Prepared};
use vanish_client::contracts::{AssetResource, ChatAttachment, OrchestrationV2TurnItem as Item};
use vanish_client::{ChatKey, FeedEvent, SaveStep, ThreadCommand};
use vanish_timeline::{RewindTarget, Timeline};

use crate::composer;
use crate::live;

/// A message that is a draft again.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatTakenBack {
    pub text: String,
    /// Comments, terminal excerpts and mentions as JSON, as a draft keeps them.
    pub parts: Vec<String>,
}

/// A message on its way back.
pub struct Rewind {
    chat: ChatKey,
    target: RewindTarget,
    draft: ChatTakenBack,
    files: Vec<ChatAttachment>,
}

pub fn target(timeline: &Timeline, turn: f64) -> Option<RewindTarget> {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    timeline.rewind_target(turn as u64)
}

impl Rewind {
    /// `turn` is the `rewindTo` of the message.
    pub fn new(chat: ChatKey, timeline: &Timeline, turn: f64, message: &str) -> Option<Self> {
        let target = target(timeline, turn)?;
        let Item::UserMessage(prompt) = &timeline.entry(message)?.item else {
            return None;
        };
        let records = prompt.context.as_ref();
        let records = records.map_or(&[][..], |context| &context.records);
        let (text, parts) = logic::draft_of(&prompt.text, records);
        Some(Self {
            chat,
            target,
            draft: ChatTakenBack {
                text,
                parts: parts.iter().map(ToString::to_string).collect(),
            },
            files: prompt.attachments.clone(),
        })
    }

    pub async fn run(self, restore_files: bool) -> Result<ChatTakenBack, String> {
        if !composer::has_room(&self.chat, self.files.len()) {
            return Err(
                "Make room for this message's attachments in the composer before rewinding."
                    .to_owned(),
            );
        }
        // Loaded first: the server may forget them with the message.
        let mut files = Files(Vec::new());
        for file in &self.files {
            files.0.push(fetch(&self.chat, file).await?);
        }
        let command = ThreadCommand::Rollback {
            scope: self.target.scope.as_str().into(),
            checkpoint: self.target.checkpoint.as_str().into(),
            restore_files: Some(restore_files),
        };
        live::command(|client| client.thread_command(self.chat.clone(), command)).await?;
        composer::give_back(&self.chat, std::mem::take(&mut files.0));
        Ok(self.draft)
    }
}

/// Copies that nobody took yet: they go when the rewind fails.
struct Files(Vec<Prepared>);

impl Drop for Files {
    fn drop(&mut self) {
        for file in &self.0 {
            // At worst a copy stays until the folder is cleaned at the next start.
            let _ = std::fs::remove_file(&file.path);
        }
    }
}

async fn fetch(chat: &ChatKey, file: &ChatAttachment) -> Result<Prepared, String> {
    let (id, name, mime, size) = match file {
        ChatAttachment::Image(file) => (&file.id, &file.name, &file.mime_type, file.size_bytes),
        ChatAttachment::File(file) => (&file.id, &file.name, &file.mime_type, file.size_bytes),
        ChatAttachment::Unknown(file) => (&file.id, &file.name, &file.mime_type, file.size_bytes),
    };
    let resource = serde_json::json!({ "_tag": "attachment", "attachmentId": id });
    let resource = serde_json::from_value(resource).map_err(|error| error.to_string())?;
    let copy = vanish_client::new_id().to_string();
    let mut path = composer::files_folder()?;
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let is_plain = !ending.is_empty() && ending.bytes().all(|c| c.is_ascii_alphanumeric());
    path.push(if is_plain {
        format!("{copy}.{ending}")
    } else {
        copy.clone()
    });
    save(chat, resource, path.clone()).await?;
    Ok(Prepared {
        id: copy,
        name: name.clone(),
        kind: match file {
            ChatAttachment::Image(_) => FileKind::Image,
            _ => FileKind::File,
        },
        mime: mime.clone(),
        path,
        owned: true,
        size,
        digest: None,
    })
}

/// Saves something of the server on this computer.
pub async fn save(chat: &ChatKey, resource: AssetResource, to: PathBuf) -> Result<(), String> {
    let mut steps = {
        // Not held while waiting: the app may stop its client meanwhile.
        let client = live::client().ok_or("Not connected to a server.")?;
        client.save_asset(chat.server.clone(), resource, to)
    };
    while let Some(step) = steps.next().await {
        match step {
            FeedEvent::Value(SaveStep::Saved) => return Ok(()),
            FeedEvent::Value(SaveStep::Received { .. }) | FeedEvent::Restarted => {}
            FeedEvent::Failed(error) => return Err(error.to_string()),
        }
    }
    Err("The connection to the server was lost.".to_owned())
}
