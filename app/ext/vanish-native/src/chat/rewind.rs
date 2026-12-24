//! Going back to before a message, which returns to the composer with all it carried.

use nsh_core::prelude::*;
use vanish_client::composer::{self as logic, FileKind, Prepared};
use vanish_client::contracts::{ChatAttachment, OrchestrationV2TurnItem as Item};
use vanish_client::{ChatKey, ThreadCommand};
use vanish_timeline::{RewindFiles, RewindTarget, Timeline};

use super::media::{self, Copies};
use crate::composer;
use crate::live;

/// A message that is a draft again.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatTakenBack {
    pub text: String,
    /// Comments, terminal excerpts and mentions as JSON, as a draft keeps them.
    pub parts: Vec<String>,
    /// Repositories that keep the changes: they had no snapshot from before.
    pub kept: Vec<String>,
}

/// A message on its way back.
pub struct Rewind {
    chat: ChatKey,
    turn: u64,
    target: RewindTarget,
    draft: ChatTakenBack,
    files: Vec<ChatAttachment>,
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn count(turn: f64) -> u64 {
    turn as u64
}

pub fn target(timeline: &Timeline, turn: f64) -> Option<RewindTarget> {
    timeline.rewind_target(count(turn))
}

/// What goes back on disk with a message, when that is wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatRewindFiles {
    /// Every file.
    Files,
    /// The repositories of a task folder; the project folder in it stays as it is.
    Repositories,
}

pub fn files(timeline: &Timeline, turn: f64) -> Option<ChatRewindFiles> {
    Some(match target(timeline, turn)?.files? {
        RewindFiles::All => ChatRewindFiles::Files,
        RewindFiles::Repositories => ChatRewindFiles::Repositories,
    })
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
            turn: count(turn),
            target,
            draft: ChatTakenBack {
                text,
                parts: parts.iter().map(ToString::to_string).collect(),
                kept: Vec::new(),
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
        let mut files = Copies::default();
        for file in &self.files {
            let (id, name, mime) = match file {
                ChatAttachment::Image(file) => (&file.id, &file.name, &file.mime_type),
                ChatAttachment::File(file) => (&file.id, &file.name, &file.mime_type),
                ChatAttachment::Unknown(file) => (&file.id, &file.name, &file.mime_type),
            };
            let kind = match file {
                ChatAttachment::Image(_) => FileKind::Image,
                _ => FileKind::File,
            };
            let resource = serde_json::json!({ "_tag": "attachment", "attachmentId": id });
            let resource = serde_json::from_value(resource).map_err(|error| error.to_string())?;
            let copy = media::fetch(&self.chat, resource, name).await?;
            files.0.push(Prepared {
                kind,
                mime: mime.clone(),
                ..copy
            });
        }
        let command = ThreadCommand::Rollback {
            scope: self.target.scope.as_str().into(),
            checkpoint: self.target.checkpoint.as_str().into(),
            restore_files: Some(restore_files),
        };
        let kept =
            live::command(|client| client.rewind(self.chat.clone(), self.turn, command)).await?;
        composer::give_back(&self.chat, std::mem::take(&mut files.0));
        Ok(ChatTakenBack { kept, ..self.draft })
    }
}
