//! Android emulators and phones of a server's computer, as their viewer sees them: the pictures of
//! a screen, the user's fingers and keys on their way to it, and which devices a chat shows.
//!
//! Nothing is sent while a screen is not shown.

mod input;
mod list;
mod screen;
mod still;
mod stream;

pub use input::{Fingers, key, scroll};
pub use list::{Opened, Sessions};
pub use screen::{DeviceScreen, ScreenLink, ScreenState};
pub use vanish_device_wire as wire;
