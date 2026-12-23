//! The WebSocket RPC protocol of the server and its clients: Effect RPC with JSON envelopes,
//! with its ack windows, frame parts, liveness rules and close codes.
//!
//! Payloads stay encoded JSON ([`Json`]); this crate does not know any method or contract type.
//! A server implements [`Service`] and calls [`serve`] for each upgraded connection. A client
//! opens a [`Client`] and calls or subscribes.

mod client;
mod envelope;
mod parts;
mod server;
mod window;
pub mod ws;

pub use client::{
    Acks, CallError, Client, ClientOptions, ConnectError, Disconnect, PingGroup, Subscription,
};
pub use envelope::{Cause, Exit, Json, Request, RequestId};
pub use parts::{PART_BYTES, split as split_frame};
pub use server::{
    Disconnected, HEARTBEAT_INTERVAL, SendError, ServeEnd, ServeOptions, Service, Sink, serve,
};
pub use window::Pacing;
