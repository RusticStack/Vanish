//! Files and comparisons: the tree of a folder, a file open in the viewer or the editor, a diff.
//! What they know lives in `vanish_client::files`; here it is asked for, kept up to date and
//! handed to TSX.

mod comparison;
mod explorer;
mod folder;
mod inside;
pub mod invented;
mod open_file;
mod search;
mod touched;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use nsh_core::prelude::*;
use vanish_client::ServerKey;
use vanish_client::contracts::AssetResource;

use crate::live;

pub fn register(registry: &mut Registry) {
    registry
        .module::<search::Files>()
        .module::<comparison::Diffs>()
        .class::<folder::ChatFolder>()
        .class::<explorer::Explorer>()
        .class::<open_file::OpenFile>()
        .class::<inside::ArchiveFile>()
        .class::<inside::DatabaseFile>()
        .class::<comparison::Comparison>();
}

fn shared(text: impl AsRef<str>) -> SharedString {
    SharedString::from(text.as_ref().to_owned())
}

fn small(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    /// To show it from its address, which only pictures, sounds and the like have.
    View,
    Bytes,
}

/// The resource a file of a folder is, whether a chat works there or not.
fn resource(folder: &str, path: &str, wanted: Wanted) -> Result<AssetResource, String> {
    let mut resource =
        serde_json::json!({ "_tag": "draft-workspace-file", "cwd": folder, "path": path });
    if wanted == Wanted::Bytes {
        resource["disposition"] = "attachment".into();
    }
    serde_json::from_value(resource).map_err(|error| error.to_string())
}

/// Where a file of a folder can be loaded from, for a while.
async fn address(
    server: &ServerKey,
    folder: &str,
    path: &str,
    wanted: Wanted,
) -> Result<String, String> {
    if crate::Live::fixtures() {
        return invented::address(folder, path);
    }
    let resource = resource(folder, path, wanted)?;
    let address = live::command(|client| client.asset_address(server.clone(), resource)).await?;
    Ok(address.url)
}

/// Bytes as an address that has them in itself.
fn as_url(kind: &str, bytes: &[u8]) -> String {
    format!("data:{kind};base64,{}", BASE64_STANDARD.encode(bytes))
}

/// All bytes of a file of a folder. `None`: there are more than `most`.
async fn bytes_up_to(
    server: &ServerKey,
    folder: &str,
    path: &str,
    most: u64,
) -> Result<Option<Vec<u8>>, String> {
    let url = address(server, folder, path, Wanted::Bytes).await?;
    // Only the invented projects answer like this.
    if let Some((_, data)) = url
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(','))
    {
        return BASE64_STANDARD
            .decode(data)
            .map(Some)
            .map_err(|error| error.to_string());
    }
    let mut request = HttpRequest::get(url);
    // One byte more than allowed tells a larger file without loading it.
    request
        .headers
        .push(("Range".to_owned(), format!("bytes=0-{most}")));
    let answer = fetch(request).await.map_err(|error| error.to_string())?;
    // There is no first byte in an empty file.
    if answer.status() == 416 {
        return Ok(Some(Vec::new()));
    }
    if !answer.ok() {
        return Err("The file could not be loaded.".to_owned());
    }
    Ok((answer.body.len() as u64 <= most).then_some(answer.body))
}
