pub mod handlers;
pub mod jwt;
pub mod middleware;
pub mod refresh;

#[cfg(test)]
mod tests;

use crate::AppState;
use axum::{Router, extract::DefaultBodyLimit, routing::post};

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
        // The refresh token is the credential here, so these are not behind
        // the access-token middleware.
        .route("/refresh", post(handlers::refresh))
        .route("/logout", post(handlers::logout))
        .merge(protected)
        // Auth payloads are tiny; reject anything larger than 16 KiB.
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(state)
}
