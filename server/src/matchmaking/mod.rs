pub mod handler;
pub mod modes;
pub mod queue;
pub mod service;

#[cfg(test)]
mod tests;

use crate::AppState;
use axum::{Router, routing::post};

pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/join", post(handler::join_queue))
        .route("/leave", post(handler::leave_queue))
        .route("/private", post(handler::create_private_room))
        .route("/private/join", post(handler::join_private_room))
        .with_state(state)
}
