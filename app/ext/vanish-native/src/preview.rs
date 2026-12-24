//! The browser that a chat shares with its agents: its tabs, the view of one of them, and what
//! the panel and the settings ask. The browser runs at the server; `vanish_client::preview` has
//! the connection to a page.

mod commands;
pub(crate) mod memory;
mod sample;
mod tabs;
mod view;

use nsh_core::prelude::*;

pub use tabs::reach_servers;

pub fn register(registry: &mut Registry) {
    registry
        .module::<commands::Browser>()
        .class::<tabs::BrowserTabs>()
        .class::<commands::BrowserServers>()
        .register::<view::BrowserPageView>();
}
