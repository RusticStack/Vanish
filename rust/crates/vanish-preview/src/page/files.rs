//! The file picker of a page.

use serde::Deserialize;
use serde_json::json;

use super::model::FrameKey;
use super::{Page, PageError};
use crate::cdp::Ignored;

/// The file input a page wants files for. It is good until its document goes away; the input need
/// not be in the document, as upload helpers click one they never add.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chooser {
    pub frame: FrameKey,
    pub node: i64,
    pub multiple: bool,
}

#[derive(Deserialize)]
struct Shown {
    accept: Option<String>,
    current: bool,
}

const SHOWN: &str = "input => ({ accept: input.getAttribute(\"accept\"), current: input.ownerDocument === document })";

impl Page {
    /// Which files the input accepts, or nothing when its document is gone.
    pub async fn accepted_files(&self, chooser: Chooser) -> Option<String> {
        let input = self
            .bridge(chooser.frame)
            .await
            .ok()?
            .resolve(chooser.node)
            .await
            .ok()?;
        let shown: Shown = input
            .bridge
            .context
            .call(SHOWN, vec![(&input).into()])
            .await
            .ok()?;
        shown.current.then(|| shown.accept.unwrap_or_default())
    }

    /// Answers a file picker.
    ///
    /// # Errors
    /// When its document is gone.
    pub async fn choose_files(&self, chooser: Chooser, files: &[String]) -> Result<(), PageError> {
        let input = self
            .bridge(chooser.frame)
            .await?
            .resolve(chooser.node)
            .await?;
        input
            .session()
            .call::<Ignored>(
                "DOM.setFileInputFiles",
                json!({ "objectId": input.object(), "files": files }),
            )
            .await?;
        Ok(())
    }
}
