pub mod handlers;
pub mod jwt;
pub mod middleware;

#[cfg(test)]
mod tests;

use crate::AppState;
use axum::{Router, routing::post};

pub fn routes(state: AppState) -> Router<AppState> {
    // Minting a WS ticket needs the caller's identity, so it sits behind the
    // same JWT middleware as the other protected routes.
    let protected = Router::new()
        .route("/ws-ticket", post(handlers::ws_ticket))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::require_auth,
        ));

    Router::new()
        .route("/register", post(handlers::register))
        .route("/login", post(handlers::login))
        .merge(protected)
        .with_state(state)
}
