//! Application state, actions, the pure reducer and effect execution.

pub mod action;
pub mod chat;
pub mod effects;
pub mod reducer;
pub mod screen;
pub mod state;

pub use action::{Action, Effect, LoginField};
pub use reducer::reduce;
pub use screen::{ReconnectTarget, Screen};
pub use state::AppState;
