use std::time::Duration;

use tokio::time::interval;
use tracing::{info, warn};
use uuid::Uuid;

use crate::AppState;
use crate::error::{AppError, AppResult};
use crate::game::map::GameMap;
use crate::room::actor::{RoomConfig, spawn_room};
use crate::ws::messages::ServerMessage;

use super::modes::{self, ModeSpec};
use super::queue::MatchmakingQueue;

/// A room that was just created for a group of players.
#[derive(Debug, Clone)]
pub struct FormedMatch {
    pub room_id: Uuid,
    pub players: Vec<Uuid>,
}

#[derive(Debug, Clone)]
pub struct JoinOutcome {
    pub queued: bool,
    pub match_found: Option<FormedMatch>,
}

fn required_players(state: &AppState, spec: ModeSpec) -> usize {
    state
        .config
        .max_players_for(spec.key)
        .unwrap_or(spec.players)
}

/// Create a room and reserve one seat per queued player. Seats are claimed
/// when each player sends `join_room`; unclaimed seats become bots after the
/// claim timeout.
async fn start_room(state: &AppState, spec: ModeSpec, players: &[Uuid]) -> AppResult<FormedMatch> {
    let required = required_players(state, spec);
    let room_id = Uuid::new_v4();

    let config = RoomConfig {
        room_id,
        mode: spec.mode,
        map_id: GameMap::default_for(spec.ctf),
        max_players: required,
        powerups_enabled: true,
        invite_code: None,
        host_id: None,
        reserved: players.to_vec(),
    };

    let handle = spawn_room(
        config,
        state.config.clone(),
        state.room_manager.clone(),
        state.redis.clone(),
        state.connections.clone(),
    );
    state.room_manager.register(handle).await;

    let mut queue = MatchmakingQueue::new(state.redis.clone());
    for player_id in players {
        queue.set_player_room(*player_id, room_id).await?;
        queue.add_room_player(room_id, *player_id).await?;
    }

    state
        .connections
        .send_many(
            players,
            &ServerMessage::MatchFound {
                room_id,
                countdown_secs: state.config.countdown_secs.min(u8::MAX as u64) as u8,
            },
        )
        .await;

    info!(
        room_id = %room_id,
        players = ?players,
        mode = %spec.key,
        "Match room created"
    );

    Ok(FormedMatch {
        room_id,
        players: players.to_vec(),
    })
}

/// Enqueue a player and form a room immediately if the queue is full.
pub async fn join_queue(
    state: &AppState,
    player_id: Uuid,
    username: &str,
    mode_key: &str,
) -> AppResult<JoinOutcome> {
    let spec = modes::spec(mode_key)?;
    let required = required_players(state, spec);
    let mut queue = MatchmakingQueue::new(state.redis.clone());

    // One room at a time: reject a live assignment, clear a stale key.
    if let Some(room_id) = queue.get_player_room(player_id).await? {
        if state.room_manager.exists(room_id).await {
            return Err(AppError::PlayerAlreadyInRoom);
        }
        queue.clear_player_room(player_id).await?;
    }

    queue.enqueue(mode_key, player_id, username).await?;

    if let Some(players) = queue.try_pop_group(mode_key, required).await? {
        // Names are removed from Redis; the room learns them on claim.
        let _names = queue.take_usernames(mode_key, &players).await?;
        let formed = start_room(state, spec, &players).await?;
        return Ok(JoinOutcome {
            queued: true,
            match_found: Some(formed),
        });
    }

    info!(player_id = %player_id, mode = %mode_key, "Player queued");
    Ok(JoinOutcome {
        queued: true,
        match_found: None,
    })
}

pub async fn leave_queue(state: &AppState, player_id: Uuid, mode_key: &str) -> AppResult<()> {
    modes::spec(mode_key)?;
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    queue.dequeue(mode_key, player_id).await
}

pub async fn leave_all_queues(state: &AppState, player_id: Uuid) -> AppResult<()> {
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    queue.dequeue_all(player_id).await
}

/// Generate a short invite code using an unambiguous alphabet.
fn invite_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let raw = Uuid::new_v4();
    raw.as_bytes()
        .iter()
        .take(6)
        .map(|byte| ALPHABET[(*byte as usize) % ALPHABET.len()] as char)
        .collect()
}

async fn allocate_invite(state: &AppState, room_id: Uuid) -> AppResult<String> {
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    for _ in 0..8 {
        let code = invite_code();
        if queue.store_invite(&code, room_id, 3600).await? {
            return Ok(code);
        }
    }
    Err(AppError::Internal(anyhow::anyhow!(
        "could not allocate a unique invite code"
    )))
}

fn validate_map(mode: ModeSpec, map_id: u8) -> AppResult<()> {
    let map = GameMap::by_id(map_id).ok_or(AppError::InvalidMap)?;
    if map.ctf != mode.ctf {
        return Err(AppError::InvalidMap);
    }
    Ok(())
}

/// Create a private room and seat the host.
pub async fn create_private_room(
    state: &AppState,
    host_id: Uuid,
    host_name: &str,
    mode_key: &str,
    map_id: u8,
) -> AppResult<(Uuid, String)> {
    let spec = modes::spec(mode_key)?;
    validate_map(spec, map_id)?;
    let required = required_players(state, spec);
    let room_id = Uuid::new_v4();
    let code = allocate_invite(state, room_id).await?;

    let config = RoomConfig {
        room_id,
        mode: spec.mode,
        map_id,
        max_players: required,
        powerups_enabled: true,
        invite_code: Some(code.clone()),
        host_id: Some(host_id),
        reserved: Vec::new(),
    };

    let handle = spawn_room(
        config,
        state.config.clone(),
        state.room_manager.clone(),
        state.redis.clone(),
        state.connections.clone(),
    );
    state.room_manager.register(handle.clone()).await;
    handle.join(host_id, host_name.to_string()).await?;

    let mut queue = MatchmakingQueue::new(state.redis.clone());
    queue.set_player_room(host_id, room_id).await?;
    queue.add_room_player(room_id, host_id).await?;

    info!(room_id = %room_id, invite = %code, "Private room created");
    Ok((room_id, code))
}

/// Join an existing private room by invite code.
pub async fn join_private_room(
    state: &AppState,
    player_id: Uuid,
    username: &str,
    code: &str,
) -> AppResult<Uuid> {
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    let room_id = queue
        .get_invite(&code.to_uppercase())
        .await?
        .ok_or_else(|| AppError::RoomNotFound(code.to_string()))?;

    let handle = state.room_manager.get(room_id).await?;
    handle.join(player_id, username.to_string()).await?;

    queue.set_player_room(player_id, room_id).await?;
    queue.add_room_player(room_id, player_id).await?;
    Ok(room_id)
}

async fn fill_timed_out_mode(state: &AppState, mode_key: &str) -> AppResult<()> {
    let spec = modes::spec(mode_key)?;
    let required = required_players(state, spec);
    let timeout = state.config.matchmaking_timeout_secs;
    let mut queue = MatchmakingQueue::new(state.redis.clone());

    let Some(players) = queue.pop_timed_out(mode_key, required, timeout).await? else {
        return Ok(());
    };
    if players.is_empty() {
        return Ok(());
    }

    let _names = queue.take_usernames(mode_key, &players).await?;
    start_room(state, spec, &players).await?;
    Ok(())
}

/// Background filler: once the oldest player in a mode has waited longer than
/// `MATCHMAKING_TIMEOUT_SECS`, start the match with bots for the missing slots.
pub fn spawn_timeout_task(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = interval(Duration::from_secs(1));
        loop {
            ticker.tick().await;
            for mode_key in modes::MODE_KEYS {
                if let Err(error) = fill_timed_out_mode(&state, mode_key).await {
                    warn!(mode = %mode_key, error = %error, "Matchmaking timeout fill failed");
                }
            }
        }
    });
}
