//! Files and comparisons: the tree of a folder, a file open in the viewer or the editor, a diff.
//! What they know lives in `vanish_client::files`; here it is asked for, kept up to date and
//! handed to TSX.

mod comparison;
mod explorer;
mod folder;
pub mod invented;
mod open_file;
mod search;
mod touched;

use nsh_core::prelude::*;
use vanish_client::ServerKey;
use vanish_client::contracts::{AssetCreateUrlInput, AssetResource, methods};

use crate::ask::ask;
use crate::live;

pub fn register(registry: &mut Registry) {
    registry
        .module::<search::Files>()
        .module::<comparison::Diffs>()
        .class::<folder::ChatFolder>()
        .class::<explorer::Explorer>()
        .class::<open_file::OpenFile>()
        .class::<comparison::Comparison>();
}

fn shared(text: impl AsRef<str>) -> SharedString {
    SharedString::from(text.as_ref().to_owned())
}

fn small(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The resource a file of a folder is, whether a chat works there or not.
fn resource(folder: &str, path: &str) -> Result<AssetResource, String> {
    let resource =
        serde_json::json!({ "_tag": "draft-workspace-file", "cwd": folder, "path": path });
    serde_json::from_value(resource).map_err(|error| error.to_string())
}

/// Where a file of a folder can be loaded from, for a while.
async fn address(server: &ServerKey, folder: &str, path: &str) -> Result<String, String> {
    let resource = resource(folder, path)?;
    if crate::Live::fixtures() {
        let input = AssetCreateUrlInput { resource };
        let answer = ask::<methods::AssetsCreateUrl>(server, &input).await?;
        return Ok(answer.relative_url);
    }
    let address = live::command(|client| client.asset_address(server.clone(), resource)).await?;
    Ok(address.url)
}
