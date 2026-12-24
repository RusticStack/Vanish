//! A picture of a device's screen in full size.

use bytes::Bytes;
use serde_json::Value;
use vanish_device_wire::screenshot_path;

use crate::errors::CommandError;
use crate::{Client, Pending, ServerKey, http, transfers};

/// A screen of 4096 by 4096 without any compression.
const LARGEST: usize = 64 * 1024 * 1024;

impl Client {
    /// The screen of a device as it is now, as PNG.
    pub fn device_screenshot(&self, server: ServerKey, device: &str) -> Pending<Bytes> {
        let path = screenshot_path(device);
        self.answer(move |core| async move {
            let target = transfers::target(&core, &server)?;
            let answer = transfers::check(http::open(&target, &path).await).await;
            answer
                .map_err(plain)?
                .read(LARGEST)
                .await
                .map_err(|_| CommandError::ConnectionLost)
        })
    }
}

/// The sentence in the error the server answers with.
fn plain(error: CommandError) -> CommandError {
    let CommandError::Refused { tag, message } = error else {
        return error;
    };
    let told = serde_json::from_str::<Value>(&message)
        .ok()
        .and_then(|error| Some(error.get("message")?.as_str()?.to_owned()));
    CommandError::Refused {
        tag,
        message: told.unwrap_or(message),
    }
}
