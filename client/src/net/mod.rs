//! Networking: the only place that touches Ply's `net` plugin.
//!
//! `client` wraps Ply's HTTP/WebSocket handles behind a poll API, `codec`
//! converts between the wire JSON and `minitank-core` message types, and
//! `conn` is the connection state machine (ticket, connect, backoff).

pub mod client;
pub mod codec;
pub mod conn;

pub use client::{HttpError, NetClient, NetEvent, ReqId};
