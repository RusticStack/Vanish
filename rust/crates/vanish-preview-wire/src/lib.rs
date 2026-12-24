//! What the app and the server share about the preview browser: the messages of a tab's stream,
//! files for a page, how an address is read, and the device sizes. No browser and no network here.

pub mod address;
pub mod stream;
pub mod upload;
pub mod viewport;
