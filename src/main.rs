#![allow(dead_code)]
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
mod matchmaking;
mod room;
mod ws;

use config::Config;
use room::manager::RoomManager;
use ws::gateway::ws_handler;
use auth::jwt::JwtService;

// ------------------------------------------------------------
// App State — shared across all handlers via Arc
// ------------------------------------------------------------
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub redis: redis::aio::ConnectionManager,
    pub room_manager: RoomManager,
    pub jwt: Arc<JwtService>,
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
        matchmaking::handler::join_queue,
        matchmaking::handler::leave_queue,
        matchmaking::handler::create_private_room,
    ),
    components(
        schemas(
            auth::handlers::RegisterRequest,
            auth::handlers::LoginRequest,
            auth::handlers::AuthResponse,
            matchmaking::handler::JoinQueueRequest,
            matchmaking::handler::JoinQueueResponse,
            matchmaking::handler::MatchFoundInfo,
            matchmaking::handler::LeaveQueueRequest,
            matchmaking::handler::LeaveQueueResponse,
            matchmaking::handler::CreatePrivateRoomRequest,
            matchmaking::handler::CreatePrivateRoomResponse,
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
        .merge(SwaggerUi::new("/swagger-ui")
            .url("/api-docs/openapi.json", ApiDoc::openapi()))
        // Public routes
        .nest("/auth", auth::routes(state.clone()))
        .route("/ws", axum::routing::get(ws_handler))
        // Protected routes
        .merge(protected)
        .layer(cors)
        .layer(TraceLayer::new_for_http())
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
    info!("Max players per room: {}", config.max_players_per_room);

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
    };

    // Build router
    let app = build_router(state);

    // Bind and serve
    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr).await?;
    info!("Server listening on http://{}", addr);
    info!("Swagger UI at http://{}/swagger-ui", addr);

    axum::serve(listener, app).await?;

    Ok(())
}