//! Shared MiniTank core: the deterministic simulation and the wire protocol.
//!
//! This crate is pure: no async runtime, no I/O, no clock and no UUID
//! generation. The server and (later) the client both depend on it.

pub mod protocol;
pub mod sim;
