//! Types of `packages/contracts/src/composerContextClipboard.ts`.

use crate::check::{self};
use crate::de;
use crate::lit;
#[allow(unused_imports)]
use crate::*;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerContextClipboardFragment {
    pub version: lit::N1,
    pub source: ComposerContextClipboardFragmentSource,
    #[serde(deserialize_with = "de_vec_composer_context_record")]
    pub records: Vec<ComposerContextRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerContextClipboardFragmentSource {
    pub environment_id: EnvironmentId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<MessageId>,
}

fn check_vec_composer_context_record(v: &mut [ComposerContextRecord]) -> check::Checked {
    check::max_items(v.len(), 200)?;
    Ok(())
}

fn de_vec_composer_context_record<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<ComposerContextRecord>, D::Error> {
    let mut value = <de::Readable<ComposerContextRecord>>::deserialize(d)?.0;
    check_vec_composer_context_record(&mut value).map_err(D::Error::custom)?;
    Ok(value)
}
