pub mod handler;
pub mod queue;

use axum::{routing::post, Router};
use crate::AppState;

pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/join", post(handler::join_queue))
        .route("/leave", post(handler::leave_queue))
        .route("/private", post(handler::create_private_room))
        .with_state(state)
}