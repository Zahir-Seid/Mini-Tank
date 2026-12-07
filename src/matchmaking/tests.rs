//! In-process integration tests for the matchmaking -> room -> WS push path.
//!
//! These use the real Redis instance from `REDIS_URL` and are skipped when it
//! is unreachable, so `cargo test` still works on a machine without Redis.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use uuid::Uuid;

use crate::AppState;
use crate::auth::jwt::JwtService;
use crate::config::Config;
use crate::matchmaking::queue::MatchmakingQueue;
use crate::matchmaking::service;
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

async fn clear_queue(state: &AppState, mode: &str) {
    let mut redis = state.redis.clone();
    let _ = redis::cmd("DEL")
        .arg(format!("matchmaking:{}", mode))
        .arg(format!("matchmaking:{}:since", mode))
        .arg(format!("matchmaking:{}:names", mode))
        .query_async::<i64>(&mut redis)
        .await;
}

fn message_type(json: &str) -> String {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|value| {
            value
                .get("type")
                .and_then(|t| t.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn two_ws_clients_get_match_found_then_snapshots() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let mode = "classic_2";
    clear_queue(&state, mode).await;

    let alice = Uuid::new_v4();
    let bob = Uuid::new_v4();

    let (alice_tx, mut alice_rx) = mpsc::channel(64);
    let (bob_tx, mut bob_rx) = mpsc::channel(64);
    state.connections.register(alice, alice_tx).await;
    state.connections.register(bob, bob_tx).await;

    // First player queues and waits.
    let first = service::join_queue(&state, alice, "alice", mode)
        .await
        .expect("alice enqueues");
    assert!(
        first.match_found.is_none(),
        "one player must not start a match"
    );

    // Second player completes the pair.
    let second = service::join_queue(&state, bob, "bob", mode)
        .await
        .expect("bob enqueues");
    let formed = second.match_found.expect("match formed");
    assert_eq!(formed.players.len(), 2);
    assert_eq!(formed.players.len(), state.config.max_players_classic_2);

    // Both connections receive `match_found` over the registry.
    for rx in [&mut alice_rx, &mut bob_rx] {
        let json = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("match_found within 2s")
            .expect("channel open");
        assert_eq!(message_type(&json), "match_found", "got {json}");
    }

    // The room emits snapshots on its broadcast channel.
    let handle = state
        .room_manager
        .get(formed.room_id)
        .await
        .expect("room registered");
    let mut snapshots = handle.subscribe();
    let json = tokio::time::timeout(Duration::from_secs(2), snapshots.recv())
        .await
        .expect("snapshot within 2s")
        .expect("broadcast open");
    assert_eq!(message_type(&json), "snapshot", "got {json}");

    let _ = handle.room_state().await.expect("room state available");

    // Cleanup.
    clear_queue(&state, mode).await;
    let _ = handle.shutdown().await;
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    let _ = queue.clear_player_room(alice).await;
    let _ = queue.clear_player_room(bob).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
}
