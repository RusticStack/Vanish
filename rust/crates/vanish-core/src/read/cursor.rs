//! The token a client sends back to read the rows before the ones it has.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::model::Error;

const MAX_LENGTH: usize = 4096;

/// The oldest row a client holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Cursor {
    pub v: u8,
    pub seq: u64,
    /// The thread the row's item belongs to, and the item.
    pub st: String,
    pub si: String,
    /// Its position among the rows of the view it came from.
    pub p: u64,
    /// The item's place in its thread, for a row of the thread itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub o: Option<u64>,
    /// The row itself belongs to the page.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inclusive: bool,
}

impl Cursor {
    pub(crate) fn encode(&self) -> Result<String, Error> {
        let json = serde_json::to_vec(self).map_err(|error| Error::StoredRecord {
            table: "items",
            cause: error.to_string(),
        })?;
        Ok(URL_SAFE_NO_PAD.encode(json))
    }

    pub(crate) fn decode(text: &str) -> Result<Self, Error> {
        let invalid = || Error::InvalidHistoryCursor;
        if text.is_empty() || text.len() > MAX_LENGTH {
            return Err(invalid());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(text.trim_end_matches('='))
            .map_err(|_| invalid())?;
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(cursor) if cursor.v == 1 => Ok(cursor),
            _ => Err(invalid()),
        }
    }
}
