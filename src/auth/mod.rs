pub mod handlers;
pub mod jwt;
pub mod middleware;

use crate::AppState;
use axum::{Router, routing::post};

pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/register", post(handlers::register))
        .route("/login", post(handlers::login))
        .with_state(state)
}
