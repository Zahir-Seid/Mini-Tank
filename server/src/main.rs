use anyhow::Result;
use axum::Router;
use axum::http::HeaderValue;
use std::sync::Arc;
use tokio::net::TcpListener;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing::info;
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

mod auth;
mod config;
mod error;
mod limits;
mod matchmaking;
mod room;
mod ws;

#[cfg(test)]
mod test_support;

use auth::jwt::JwtService;
use config::Config;
use room::manager::RoomManager;
use ws::gateway::ws_handler;

// ------------------------------------------------------------
// App State — shared across all handlers via Arc
// ------------------------------------------------------------
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub redis: redis::aio::ConnectionManager,
    pub room_manager: RoomManager,
    pub jwt: Arc<JwtService>,
    /// player_id -> outbound WS channel (single-instance push path).
    pub connections: ws::registry::ConnectionRegistry,
}

// ------------------------------------------------------------
// OpenAPI doc root — we'll add each module's paths as we build
// ------------------------------------------------------------
#[derive(OpenApi)]
#[openapi(
    info(
        title = "MiniTank Arena API",
        version = "1.0.0",
        description = "Real-time multiplayer tank game backend"
    ),
    paths(
        auth::handlers::register,
        auth::handlers::login,
        auth::handlers::refresh,
        auth::handlers::logout,
        auth::handlers::ws_ticket,
        matchmaking::handler::join_queue,
        matchmaking::handler::leave_queue,
        matchmaking::handler::create_private_room,
        matchmaking::handler::join_private_room,
    ),
    components(
        schemas(
            auth::handlers::RegisterRequest,
            auth::handlers::LoginRequest,
            auth::handlers::AuthResponse,
            auth::handlers::TokenResponse,
            auth::handlers::RefreshRequest,
            auth::handlers::LogoutRequest,
            auth::handlers::WsTicketResponse,
            matchmaking::handler::JoinQueueRequest,
            matchmaking::handler::JoinQueueResponse,
            matchmaking::handler::MatchFoundInfo,
            matchmaking::handler::LeaveQueueRequest,
            matchmaking::handler::LeaveQueueResponse,
            matchmaking::handler::CreatePrivateRoomRequest,
            matchmaking::handler::CreatePrivateRoomResponse,
            matchmaking::handler::JoinPrivateRoomRequest,
            matchmaking::handler::JoinPrivateRoomResponse,
            minitank_core::protocol::snapshot::RoomStateDto,
            minitank_core::protocol::snapshot::SnapshotDto,
            minitank_core::protocol::messages::ClientMessage,
            minitank_core::protocol::messages::ServerMessage,
        )
    ),
    tags(
        (name = "auth", description = "Authentication endpoints"),
        (name = "matchmaking", description = "Matchmaking endpoints"),
        (name = "room", description = "Room management endpoints"),
    )
)]
struct ApiDoc;

// ------------------------------------------------------------
// Router — each module owns its own routes, we merge them here
// ------------------------------------------------------------
fn build_router(state: AppState) -> Router {
    // CORS is an explicit allowlist: an empty list means same-origin only.
    // Headers are listed explicitly: a wildcard does not cover Authorization,
    // which the WS-ticket request sends (Firefox rejects it).
    let cors = if state.config.cors_origins.is_empty() {
        CorsLayer::new().allow_methods(Any).allow_headers([
            axum::http::header::AUTHORIZATION,
            axum::http::header::CONTENT_TYPE,
            axum::http::header::ACCEPT,
        ])
    } else {
        let origins: Vec<HeaderValue> = state
            .config
            .cors_origins
            .iter()
            .filter_map(|origin| match HeaderValue::from_str(origin) {
                Ok(value) => Some(value),
                Err(error) => {
                    tracing::warn!(origin = %origin, error = %error, "Ignoring invalid CORS origin");
                    None
                }
            })
            .collect();
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(origins))
            .allow_methods(Any)
            .allow_headers([
                axum::http::header::AUTHORIZATION,
                axum::http::header::CONTENT_TYPE,
                axum::http::header::ACCEPT,
            ])
    };

    // Protected routes — require valid JWT. Layer the nested router before
    // merging so the auth middleware does not wrap the app-wide 404 fallback.
    let protected = matchmaking::routes(state.clone()).layer(axum::middleware::from_fn_with_state(
        state.clone(),
        auth::middleware::require_auth,
    ));

    let mut router = Router::new()
        // Public routes
        .route("/health", axum::routing::get(health))
        .nest("/auth", auth::routes(state.clone()))
        .route("/ws", axum::routing::get(ws_handler))
        // Protected routes
        .nest("/matchmaking", protected);

    if state.config.enable_swagger {
        router = router
            .merge(SwaggerUi::new("/swagger-ui").url("/api-docs/openapi.json", ApiDoc::openapi()));
    }

    router
        .layer(cors)
        // Log only method + path: query strings can carry one-time WS tickets.
        .layer(
            TraceLayer::new_for_http().make_span_with(|request: &axum::http::Request<_>| {
                tracing::info_span!(
                    "http",
                    method = %request.method(),
                    path = %request.uri().path()
                )
            }),
        )
        .with_state(state)
}

// ------------------------------------------------------------
// Entry point
// ------------------------------------------------------------
/// Liveness probe for the deployment platform.
async fn health() -> &'static str {
    "ok"
}

#[tokio::main]
async fn main() -> Result<()> {
    // Load config
    let config = Arc::new(Config::from_env()?);
    config.validate()?;

    // Init tracing
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                // Quiet by default for staging/testers; RUST_LOG=debug brings
                // the per-tick and HTTP logs back for development.
                .unwrap_or_else(|_| "warn".into()),
        )
        .init();

    info!("Starting MiniTank Arena...");
    info!("Tick rate: {}Hz", config.tick_rate_hz);
    info!("Matchmaking timeout: {}s", config.matchmaking_timeout_secs);

    // Connect to Redis
    let redis_client = redis::Client::open(config.redis_url.clone())?;
    let redis = redis::aio::ConnectionManager::new(redis_client).await?;
    info!("Connected to Redis at {}", config.redis_url);

    // Build app state
    let state = AppState {
        config: config.clone(),
        redis,
        room_manager: RoomManager::new(),
        jwt: Arc::new(JwtService::new(&config)),
        connections: ws::registry::ConnectionRegistry::new(),
    };

    // Background filler: start matches with bots when players wait too long.
    matchmaking::service::spawn_timeout_task(state.clone());

    // Build router
    let app = build_router(state);

    // Bind and serve
    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr).await?;
    info!("Server listening on http://{}", addr);
    if config.enable_swagger {
        info!("Swagger UI at http://{}/swagger-ui", addr);
    }

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::Service;

    async fn state_with<F>(apply: F) -> Option<AppState>
    where
        F: FnOnce(&mut Config),
    {
        let mut state = crate::test_support::test_state().await?;
        let mut config = (*state.config).clone();
        apply(&mut config);
        state.config = Arc::new(config);
        Some(state)
    }

    fn options(origin: &str, uri: &str) -> Request<Body> {
        Request::builder()
            .method("OPTIONS")
            .uri(uri)
            .header("origin", origin)
            .header("access-control-request-method", "POST")
            .body(Body::empty())
            .expect("request")
    }

    #[tokio::test]
    async fn cors_allowlist_is_enforced() {
        let Some(state) = state_with(|config| {
            config.cors_origins = vec!["https://game.example".into()];
        })
        .await
        else {
            eprintln!("skipping: Redis unavailable");
            return;
        };

        let mut app = build_router(state);
        let response = app
            .call(options("https://game.example", "/auth/login"))
            .await
            .expect("response");
        assert_eq!(
            response
                .headers()
                .get("access-control-allow-origin")
                .and_then(|value| value.to_str().ok()),
            Some("https://game.example")
        );
        // A wildcard does not cover Authorization (sent by the WS-ticket
        // request), so the header must be listed explicitly.
        let allow_headers = response
            .headers()
            .get("access-control-allow-headers")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        assert!(
            allow_headers.contains("authorization"),
            "Authorization must be an explicit CORS allow-header, got {allow_headers:?}"
        );
    }

    #[tokio::test]
    async fn cors_is_same_origin_by_default() {
        let Some(state) = state_with(|_| {}).await else {
            eprintln!("skipping: Redis unavailable");
            return;
        };

        let mut app = build_router(state);
        let response = app
            .call(options("https://evil.example", "/auth/login"))
            .await
            .expect("response");
        assert!(
            response
                .headers()
                .get("access-control-allow-origin")
                .is_none()
        );
    }

    #[tokio::test]
    async fn health_endpoint_is_public() {
        let Some(state) = state_with(|_| {}).await else {
            eprintln!("skipping: Redis unavailable");
            return;
        };
        let mut app = build_router(state);
        let response = app
            .call(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn swagger_is_opt_in() {
        let Some(disabled) = state_with(|config| config.enable_swagger = false).await else {
            eprintln!("skipping: Redis unavailable");
            return;
        };
        let mut app = build_router(disabled.clone());
        let response = app
            .call(
                Request::builder()
                    .uri("/swagger-ui")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        let Some(enabled) = state_with(|config| config.enable_swagger = true).await else {
            return;
        };
        let mut app = build_router(enabled);
        let response = app
            .call(
                Request::builder()
                    .uri("/swagger-ui")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_ne!(response.status(), StatusCode::NOT_FOUND);
    }
}
