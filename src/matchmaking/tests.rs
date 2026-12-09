//! In-process integration tests for the matchmaking -> room -> WS push path.
//!
//! These use the real Redis instance from `REDIS_URL` and are skipped when it
//! is unreachable, so `cargo test` still works on a machine without Redis.

use std::time::Duration;

use tokio::sync::mpsc;
use uuid::Uuid;

use crate::AppState;
use crate::error::AppError;
use crate::matchmaking::queue::{MatchmakingQueue, PlayerState};
use crate::matchmaking::service;
use crate::test_support::test_state;
use crate::ws::registry::Outbound;

async fn clear_queue(state: &AppState, mode: &str) {
    let mut redis = state.redis.clone();
    let _ = redis::cmd("DEL")
        .arg(format!("matchmaking:{}", mode))
        .arg(format!("matchmaking:{}:since", mode))
        .arg(format!("matchmaking:{}:names", mode))
        .query_async::<i64>(&mut redis)
        .await;
}

/// Serializes tests that share the per-mode Redis queues.
static QUEUE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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

    let _queue_guard = QUEUE_LOCK.lock().await;

    let mode = "classic_2";
    clear_queue(&state, mode).await;

    let alice = Uuid::new_v4();
    let bob = Uuid::new_v4();

    let (alice_tx, mut alice_rx) = mpsc::channel(64);
    let (bob_tx, mut bob_rx) = mpsc::channel(64);
    state.connections.register(alice, 1, alice_tx).await;
    state.connections.register(bob, 2, bob_tx).await;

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
        let outbound = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("match_found within 2s")
            .expect("channel open");
        let Outbound::Json(json) = outbound else {
            panic!("expected a JSON push");
        };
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

    // The seat is reserved, not seated: the player claims it via join.
    let state_before = handle.room_state().await.expect("room state");
    assert!(state_before.players.is_empty());
    handle
        .join(alice, "alice".to_string())
        .await
        .expect("alice claims her reserved seat");
    let state_after = handle.room_state().await.expect("room state");
    assert_eq!(state_after.players.len(), 1);
    assert_eq!(state_after.players[0].id, alice);

    // Cleanup.
    clear_queue(&state, mode).await;
    let _ = handle.shutdown().await;
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    let _ = queue
        .release_player_state(alice, &PlayerState::in_room(handle.room_id))
        .await;
    let _ = queue
        .release_player_state(bob, &PlayerState::in_room(handle.room_id))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test]
async fn join_queue_rejects_a_player_already_in_a_live_room() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let _queue_guard = QUEUE_LOCK.lock().await;

    let mode = "classic_2";
    clear_queue(&state, mode).await;

    let host = Uuid::new_v4();
    let (room_id, _code) = service::create_private_room(&state, host, "host", mode, 1)
        .await
        .expect("private room created");

    let error = service::join_queue(&state, host, "host", mode)
        .await
        .expect_err("a player in a live room must not queue");
    assert!(matches!(error, AppError::PlayerAlreadyInRoom));

    // A stale mapping is ignored and cleared.
    let stale_player = Uuid::new_v4();
    let stale_room = Uuid::new_v4();
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    queue
        .set_player_state(stale_player, &PlayerState::in_room(stale_room))
        .await
        .expect("stale mapping");
    service::join_queue(&state, stale_player, "stale", mode)
        .await
        .expect("stale room key must not block queueing");

    // Cleanup.
    if let Ok(handle) = state.room_manager.get(room_id).await {
        let _ = handle.shutdown().await;
    }
    queue
        .release_player_state(host, &PlayerState::in_room(room_id))
        .await
        .ok();
    queue
        .release_player_state(stale_player, &PlayerState::in_room(stale_room))
        .await
        .ok();
    clear_queue(&state, mode).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[test]
fn player_state_values_round_trip() {
    let queued = PlayerState::queued("ctf_2v2");
    assert_eq!(queued, "queued:ctf_2v2");
    assert_eq!(
        PlayerState::parse(&queued),
        Some(PlayerState::Queued("ctf_2v2".to_string()))
    );

    let room_id = Uuid::new_v4();
    let in_room = PlayerState::in_room(room_id);
    assert_eq!(
        PlayerState::parse(&in_room),
        Some(PlayerState::Room(room_id))
    );
    assert_eq!(PlayerState::parse("garbage"), None);
}

#[tokio::test]
async fn concurrent_queue_joins_to_two_modes_leave_one_winner() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let _queue_guard = QUEUE_LOCK.lock().await;

    let player = Uuid::new_v4();
    for mode in ["classic_2", "ctf_2v2"] {
        clear_queue(&state, mode).await;
    }

    let (first, second) = tokio::join!(
        service::join_queue(&state, player, "racer", "classic_2"),
        service::join_queue(&state, player, "racer", "ctf_2v2"),
    );
    let wins = [first.is_ok(), second.is_ok()]
        .into_iter()
        .filter(|won| *won)
        .count();
    assert_eq!(wins, 1, "exactly one mode may win: {first:?} / {second:?}");

    service::leave_all_queues(&state, player)
        .await
        .expect("cleanup queues");
    for mode in ["classic_2", "ctf_2v2"] {
        clear_queue(&state, mode).await;
    }
}

#[tokio::test]
async fn join_room_by_uuid_needs_a_seat_or_invite() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let host = Uuid::new_v4();
    let (room_id, _code) = service::create_private_room(&state, host, "host", "classic_2", 1)
        .await
        .expect("private room created");
    let handle = state.room_manager.get(room_id).await.expect("room handle");

    let stranger = Uuid::new_v4();
    let error = handle
        .join(stranger, "stranger".to_string())
        .await
        .expect_err("join_room by UUID must not bypass the invite code");
    assert!(matches!(error, AppError::Unauthorized));

    handle
        .join_invited(stranger, "stranger".to_string())
        .await
        .expect("the invite path seats the player");

    let _ = handle.shutdown().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test]
async fn invite_codes_are_eight_unambiguous_chars() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let host = Uuid::new_v4();
    let (room_id, code) = service::create_private_room(&state, host, "host", "classic_2", 1)
        .await
        .expect("private room created");

    assert_eq!(code.len(), 8, "code was {code}");
    assert!(
        code.chars()
            .all(|c| "ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(c)),
        "ambiguous character in {code}"
    );

    if let Ok(handle) = state.room_manager.get(room_id).await {
        let _ = handle.shutdown().await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
}
