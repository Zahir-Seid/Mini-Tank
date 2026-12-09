use anyhow::Result;
use axum::Router;
use std::sync::Arc;
use tokio::net::TcpListener;
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing::info;
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

mod auth;
mod config;
mod error;
mod game;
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
            crate::game::snapshot::RoomStateDto,
            crate::game::snapshot::SnapshotDto,
            crate::ws::messages::ClientMessage,
            crate::ws::messages::ServerMessage,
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
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    // Protected routes — require valid JWT
    let protected = Router::new()
        .nest("/matchmaking", matchmaking::routes(state.clone()))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::middleware::require_auth,
        ));

    Router::new()
        .merge(SwaggerUi::new("/swagger-ui").url("/api-docs/openapi.json", ApiDoc::openapi()))
        // Public routes
        .nest("/auth", auth::routes(state.clone()))
        .route("/ws", axum::routing::get(ws_handler))
        // Protected routes
        .merge(protected)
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
#[tokio::main]
async fn main() -> Result<()> {
    // Load config
    let config = Arc::new(Config::from_env()?);

    // Init tracing
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "minitank=debug,tower_http=debug".into()),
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
    info!("Swagger UI at http://{}/swagger-ui", addr);

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;

    Ok(())
}
