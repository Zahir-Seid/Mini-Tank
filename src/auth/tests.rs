//! Auth integration tests. The WS ticket test uses the real Redis from
//! `REDIS_URL` and is skipped when it is unreachable, like the matchmaking
//! integration test.

use std::sync::Arc;

use axum::Extension;
use axum::extract::State;
use uuid::Uuid;

use crate::AppState;
use crate::auth::handlers::{redeem_ws_ticket, ws_ticket, ws_ticket_key};
use crate::auth::jwt::{Claims, JwtService};
use crate::config::Config;
use crate::room::manager::RoomManager;
use crate::ws::registry::ConnectionRegistry;

async fn test_state() -> Option<AppState> {
    let config = Arc::new(Config {
        host: "127.0.0.1".into(),
        port: 0,
        jwt_secret: "test-secret".into(),
        jwt_expiry_hours: 1,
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
    });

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

#[tokio::test]
async fn ws_ticket_is_single_use_and_short_lived() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let player_id = Uuid::new_v4();
    let claims = Claims {
        sub: player_id.to_string(),
        username: "ticket-user".to_string(),
        iat: 0,
        exp: u64::MAX,
    };

    let axum::Json(response) = ws_ticket(State(state.clone()), Extension(claims))
        .await
        .expect("ticket minted");
    assert_eq!(response.expires_in, 30);

    let mut redis = state.redis.clone();
    let ttl: i64 = redis::cmd("TTL")
        .arg(ws_ticket_key(&response.ticket))
        .query_async(&mut redis)
        .await
        .expect("ttl readable");
    assert!((0..=30).contains(&ttl), "ticket ttl was {ttl}");

    let first = redeem_ws_ticket(&mut redis, &response.ticket)
        .await
        .expect("first redeem succeeds");
    assert_eq!(first.player_id, player_id);
    assert_eq!(first.username, "ticket-user");

    assert!(
        redeem_ws_ticket(&mut redis, &response.ticket)
            .await
            .is_none(),
        "a ticket must only be usable once"
    );
}
