//! Pictures and files of a chat, brought to this computer.

use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use vanish_client::composer::{FileKind, Prepared};
use vanish_client::contracts::AssetResource;
use vanish_client::{ChatKey, FeedEvent, SaveStep};

use crate::composer;
use crate::live;

/// Copies that nobody took yet: they go when what they are for fails.
#[derive(Default)]
pub struct Copies(pub Vec<Prepared>);

impl Drop for Copies {
    fn drop(&mut self) {
        for file in &self.0 {
            // At worst a copy stays until the folder is cleaned at the next start.
            let _ = std::fs::remove_file(&file.path);
        }
    }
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

/// What a picture is, by how it begins.
fn picture(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

/// A copy among the files of the message fields, ready to be attached.
pub async fn fetch(
    chat: &ChatKey,
    resource: AssetResource,
    name: &str,
) -> Result<Prepared, String> {
    let id = vanish_client::new_id().to_string();
    let mut path = composer::files_folder()?;
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let is_plain = !ending.is_empty() && ending.bytes().all(|c| c.is_ascii_alphanumeric());
    path.push(if is_plain {
        format!("{id}.{ending}")
    } else {
        id.clone()
    });
    save(chat, resource, path.clone()).await?;
    let mut copy = Copies(vec![Prepared {
        id,
        name: name.to_owned(),
        kind: FileKind::File,
        mime: "application/octet-stream".to_owned(),
        path,
        owned: true,
        size: 0,
        digest: None,
    }]);
    let file = &mut copy.0[0];
    let mut start = [0; 16];
    let read = std::fs::File::open(&file.path).and_then(|mut opened| {
        use std::io::Read;
        file.size = opened.metadata()?.len();
        opened.read(&mut start)
    });
    let read = read.map_err(|error| error.to_string())?;
    if let Some(mime) = picture(&start[..read]) {
        (file.kind, file.mime) = (FileKind::Image, mime.to_owned());
    }
    copy.0.pop().ok_or_else(|| "The file is gone.".to_owned())
}

/// A picture as an address that has all of it, which the clipboard takes.
pub async fn data_url(chat: &ChatKey, resource: AssetResource) -> Result<String, String> {
    let copy = Copies(vec![fetch(chat, resource, "picture").await?]);
    let file = &copy.0[0];
    if file.kind != FileKind::Image {
        return Err("Only PNG, JPEG, GIF and WebP pictures can be copied.".to_owned());
    }
    let bytes = std::fs::read(&file.path).map_err(|error| error.to_string())?;
    Ok(format!(
        "data:{};base64,{}",
        file.mime,
        BASE64.encode(bytes)
    ))
}

/// Puts a copy into the chat's message field.
pub async fn attach(chat: &ChatKey, resource: AssetResource, name: &str) -> Result<(), String> {
    if !composer::has_room(chat, 1) {
        return Err("This message has as many attachments as it can take.".to_owned());
    }
    let copy = fetch(chat, resource, name).await?;
    composer::give_back(chat, vec![copy]);
    Ok(())
}
