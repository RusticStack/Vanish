//! Android emulators and phones of a server's computer: which there are, which of them a chat shows,
//! what is changed on one, and the view of its screen. `vanish_client::device` has the connection
//! to a screen.

mod devices;
mod sample;
mod view;

use nsh_core::prelude::*;

pub fn register(registry: &mut Registry) {
    registry
        .class::<devices::Devices>()
        .register::<view::DeviceScreenView>();
}
