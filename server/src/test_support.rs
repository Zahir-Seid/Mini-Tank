//! Shared helpers for integration tests that need a real Redis.
//! Tests are skipped by their callers when Redis is unreachable.

use std::sync::Arc;

use crate::AppState;
use crate::auth::jwt::JwtService;
use crate::config::Config;
use crate::room::manager::RoomManager;
use crate::ws::registry::ConnectionRegistry;

pub fn test_config() -> Arc<Config> {
    Arc::new(Config {
        host: "127.0.0.1".into(),
        port: 0,
        jwt_secret: "test-secret".into(),
        jwt_expiry_hours: 1,
        refresh_token_ttl_days: 7,
        redis_url: std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into()),
        tick_rate_hz: 30,
        countdown_secs: 5,
        max_players_classic_2: 2,
        max_players_classic_3: 3,
        max_players_classic_4: 4,
        max_players_ctf_2v2: 4,
        max_players_ctf_3v3: 6,
        reconnect_window_secs: 5,
        matchmaking_timeout_secs: 30,
        trusted_proxy: false,
        max_rooms: 1000,
        cors_origins: Vec::new(),
        enable_swagger: false,
    })
}

pub async fn test_state() -> Option<AppState> {
    test_state_with((*test_config()).clone()).await
}

pub async fn test_state_with(config: Config) -> Option<AppState> {
    let config = Arc::new(config);
    let client = redis::Client::open(config.redis_url.clone()).ok()?;
    let redis = redis::aio::ConnectionManager::new(client).await.ok()?;

    Some(AppState {
        config: config.clone(),
        redis,
        room_manager: RoomManager::new(),
        jwt: Arc::new(JwtService::new(&config)),
        connections: ConnectionRegistry::new(),
    })
}

/// Serializes tests that share the per-mode Redis matchmaking queues.
pub static QUEUE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
