//! In-process integration tests for the matchmaking -> room -> WS push path.
//!
//! These use the real Redis instance from `REDIS_URL` and are skipped when it
//! is unreachable, so `cargo test` still works on a machine without Redis.

use std::time::Duration;

use tokio::sync::{broadcast, mpsc};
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

/// Wait for a snapshot whose tank for `player_id` satisfies `predicate`.
async fn wait_for_tank(
    snapshots: &mut broadcast::Receiver<String>,
    player_id: Uuid,
    predicate: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let target = player_id.to_string();
    for _ in 0..180 {
        let json = tokio::time::timeout(Duration::from_secs(2), snapshots.recv())
            .await
            .expect("snapshot within 2s")
            .expect("broadcast open");
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&json) else {
            continue;
        };
        if value.get("type").and_then(|t| t.as_str()) != Some("snapshot") {
            continue;
        }
        let Some(tanks) = value.pointer("/snapshot/tanks").and_then(|t| t.as_array()) else {
            continue;
        };
        if let Some(tank) = tanks
            .iter()
            .find(|t| t.get("id").and_then(|id| id.as_str()) == Some(target.as_str()))
            && predicate(tank)
        {
            return tank.clone();
        }
    }
    panic!("no matching tank snapshot for {player_id}");
}

#[tokio::test]
async fn two_ws_clients_get_match_found_then_snapshots() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let _queue_guard = crate::test_support::QUEUE_LOCK.lock().await;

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

    let _queue_guard = crate::test_support::QUEUE_LOCK.lock().await;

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

    let _queue_guard = crate::test_support::QUEUE_LOCK.lock().await;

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

#[tokio::test]
async fn stale_disconnect_after_reconnect_is_ignored() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let host = Uuid::new_v4();
    let guest = Uuid::new_v4();
    let (room_id, _code) = service::create_private_room(&state, host, "host", "classic_2", 1)
        .await
        .expect("private room created");
    let handle = state.room_manager.get(room_id).await.expect("room handle");
    handle
        .join_invited(guest, "guest".to_string())
        .await
        .expect("guest seated");

    // Socket 10 is the newest; a disconnect and a join from socket 3 are stale.
    handle.reconnect(guest, 10).await.expect("reconnect");
    handle
        .disconnect(guest, 3)
        .await
        .expect("stale disconnect is a no-op");
    assert!(
        matches!(
            handle.join_connection(guest, "guest".to_string(), 3).await,
            Err(AppError::Unauthorized)
        ),
        "a stale socket must not attach"
    );

    // Give the actor time to apply the (ignored) disconnect.
    tokio::time::sleep(Duration::from_millis(150)).await;
    let mut snapshots = handle.subscribe();
    let tank = wait_for_tank(&mut snapshots, guest, |tank| {
        tank.get("disconnected").and_then(|v| v.as_bool()) == Some(false)
    })
    .await;
    assert_eq!(tank["bot"], false);

    // The newest socket's disconnect is honored.
    handle
        .disconnect(guest, 10)
        .await
        .expect("current disconnect");
    wait_for_tank(&mut snapshots, guest, |tank| {
        tank.get("disconnected").and_then(|v| v.as_bool()) == Some(true)
    })
    .await;

    let _ = handle.shutdown().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test]
async fn stalled_client_does_not_block_cleanup() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let host = Uuid::new_v4();
    let (room_id, _code) = service::create_private_room(&state, host, "host", "classic_2", 1)
        .await
        .expect("private room created");
    let handle = state.room_manager.get(room_id).await.expect("room handle");

    // A client that never reads: its one-slot outbound queue is already full.
    let (stalled_tx, _stalled_rx) = mpsc::channel(1);
    stalled_tx
        .try_send(Outbound::Json(r#"{"type":"match_found"}"#.into()))
        .expect("fill the stalled queue");
    state.connections.register(host, 999, stalled_tx).await;

    tokio::time::timeout(Duration::from_secs(2), handle.shutdown())
        .await
        .expect("shutdown must not wait for a client")
        .expect("shutdown sent");

    let mut queue = MatchmakingQueue::new(state.redis.clone());
    let mut released = false;
    for _ in 0..100 {
        if queue
            .get_player_state(host)
            .await
            .expect("player state")
            .is_none()
        {
            released = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert!(released, "cleanup must release the state key");
    assert!(!state.room_manager.exists(room_id).await);
    assert!(!state.connections.is_connected(host).await);
}

#[tokio::test]
async fn unclaimed_reserved_seats_release_their_state_keys() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let _queue_guard = crate::test_support::QUEUE_LOCK.lock().await;
    let mode = "classic_2";
    clear_queue(&state, mode).await;

    let alice = Uuid::new_v4();
    let bob = Uuid::new_v4();
    let first = service::join_queue(&state, alice, "alice", mode)
        .await
        .expect("alice queues");
    assert!(first.match_found.is_none());

    let formed = service::join_queue(&state, bob, "bob", mode)
        .await
        .expect("bob queues")
        .match_found
        .expect("match formed");

    let mut queue = MatchmakingQueue::new(state.redis.clone());
    let room_state = PlayerState::in_room(formed.room_id);
    for player in [alice, bob] {
        assert_eq!(
            queue
                .get_player_state(player)
                .await
                .expect("state")
                .as_deref(),
            Some(room_state.as_str()),
            "seat reservation must be recorded"
        );
    }

    // Neither player claims a seat; cleanup still releases both keys.
    let handle = state
        .room_manager
        .get(formed.room_id)
        .await
        .expect("room handle");
    handle.shutdown().await.expect("shutdown sent");

    for _ in 0..100 {
        let alice_state = queue.get_player_state(alice).await.expect("state");
        let bob_state = queue.get_player_state(bob).await.expect("state");
        if alice_state.is_none() && bob_state.is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert!(
        queue
            .get_player_state(alice)
            .await
            .expect("state")
            .is_none(),
        "unclaimed seat must not leak the key"
    );
    assert!(
        queue.get_player_state(bob).await.expect("state").is_none(),
        "unclaimed seat must not leak the key"
    );
    clear_queue(&state, mode).await;
}

#[tokio::test]
async fn room_actions_reject_bad_actor_or_phase() {
    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let host = Uuid::new_v4();
    // classic_3 leaves a free seat so the host's early start is still Waiting.
    let (room_id, _code) = service::create_private_room(&state, host, "host", "classic_3", 1)
        .await
        .expect("private room created");
    let handle = state.room_manager.get(room_id).await.expect("room handle");

    // A stranger who is not seated cannot chat or start.
    let stranger = Uuid::new_v4();
    assert!(matches!(
        handle.chat(stranger, "hello".to_string()).await,
        Err(AppError::InvalidState)
    ));
    assert!(matches!(
        handle.start_room(stranger).await,
        Err(AppError::Unauthorized)
    ));

    // Rematch before the match is over is rejected.
    assert!(matches!(
        handle.rematch(host).await,
        Err(AppError::InvalidState)
    ));

    let guest = Uuid::new_v4();
    handle
        .join_invited(guest, "guest".to_string())
        .await
        .expect("guest seated");

    // Non-host cannot start; the host can, but only once.
    assert!(matches!(
        handle.start_room(guest).await,
        Err(AppError::Unauthorized)
    ));
    handle.start_room(host).await.expect("host starts");
    assert!(matches!(
        handle.start_room(host).await,
        Err(AppError::InvalidState)
    ));

    // A seated player may chat.
    handle
        .chat(guest, "gg".to_string())
        .await
        .expect("seated chat");

    let _ = handle.shutdown().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// A matchmaking timeout starts the match even when the queue is short; the
/// empty seats must become bots instead of waiting forever for players.
#[tokio::test]
async fn timed_out_queue_fills_the_room_with_bots() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let Some(state) = test_state().await else {
        eprintln!("skipping: Redis unavailable");
        return;
    };

    let _queue_guard = crate::test_support::QUEUE_LOCK.lock().await;

    let mode = "classic_4";
    clear_queue(&state, mode).await;

    let player = Uuid::new_v4();
    service::join_queue(&state, player, "solo", mode)
        .await
        .expect("player queues");

    // Pretend the player has waited past MATCHMAKING_TIMEOUT_SECS.
    let mut redis = state.redis.clone();
    let old = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(3600);
    // `since` is a hash: player id -> waiting since (seconds).
    redis::cmd("HSET")
        .arg(format!("matchmaking:{mode}:since"))
        .arg(player.to_string())
        .arg(old.to_string())
        .query_async::<()>(&mut redis)
        .await
        .expect("rewind wait timestamp");

    service::fill_timed_out_mode(&state, mode)
        .await
        .expect("timeout fill");

    let mut queue = MatchmakingQueue::new(state.redis.clone());
    let value = queue
        .get_player_state(player)
        .await
        .expect("state readable")
        .expect("room assignment");
    let Some(PlayerState::Room(room_id)) = PlayerState::parse(&value) else {
        panic!("not assigned to a room: {value}");
    };

    let handle = state.room_manager.get(room_id).await.expect("room handle");
    let dto = handle.room_state().await.expect("room state");
    let max = state.config.max_players_classic_4;
    assert_eq!(
        dto.players.len(),
        max - 1,
        "every unreserved seat must be a bot, the human keeps their reservation"
    );
    assert!(
        dto.players.iter().all(|p| p.username.starts_with("Bot")),
        "only bots are seated before the human claims"
    );

    // The human can still claim their seat.
    handle
        .join(player, "solo".to_string())
        .await
        .expect("claim the reserved seat");
    let dto = handle.room_state().await.expect("room state");
    assert_eq!(dto.players.len(), max);

    let _ = handle.shutdown().await;
    let _ = queue
        .release_player_state(player, &PlayerState::in_room(room_id))
        .await;
    clear_queue(&state, mode).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
}
