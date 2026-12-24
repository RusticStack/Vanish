//! Android emulators and phones of the server's computer: seen and used from the app and by agents.

mod act;
mod adb;
mod avd;
mod elements;
mod emulator;
mod error;
mod process;
mod scrcpy;
mod screen;
mod sdk;
mod service;
mod settings;
mod still;
mod tools;

pub use service::{Devices, DevicesOptions};
pub use tools::{ToolAnswer, ToolContent};
