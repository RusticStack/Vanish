//! What the Vanish server does with the computer it runs on: opening editors and the file manager,
//! the use of processes, processors, memory and disks, the local web servers of agents and
//! terminals, its network addresses, and keeping the computer awake.

// The errors are those of the contract, and none is on a hot path.
#![allow(clippy::result_large_err)]

mod awake;
mod cached;
mod disk;
mod editors;
mod env;
mod host;
mod launch;
mod live;
#[cfg(target_os = "linux")]
mod network;
mod ports;
mod power;
mod processes;
#[cfg(windows)]
mod sys;
mod time;

pub use awake::{Awake, KeepAwake};
#[cfg(target_os = "linux")]
pub use disk::disable_copy_on_write;
pub use disk::{DiskSpace, disk_space, reclaimable_bytes};
pub use editors::{Editors, InstalledEditors};
pub use host::{AgentGroup, AgentGroups, HostResources};
pub use live::Watch;
#[cfg(target_os = "linux")]
pub use network::{are_on_network_cards, internet_address};
pub use ports::{AgentRun, CommandStops, LocalServers, LocalServersWatch};
pub use power::{PowerState, power_state};
pub use processes::Processes;
#[cfg(windows)]
pub use sys::saved_paths;
