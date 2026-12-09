use std::time::Duration;

use tokio::time::interval;
use tracing::{info, warn};
use uuid::Uuid;

use crate::AppState;
use crate::error::{AppError, AppResult};
use crate::room::actor::{RoomConfig, spawn_room};
use minitank_core::protocol::messages::ServerMessage;
use minitank_core::sim::map::GameMap;

use super::modes::{self, ModeSpec};
use super::queue::{MatchmakingQueue, PlayerState};
use crate::limits::RateLimiter;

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

/// Acquire `queued:<mode>`. Rejects while the player is in a live room or
/// already queued in any mode; stale keys are cleared.
async fn claim_queue_state(state: &AppState, player_id: Uuid, mode: &str) -> AppResult<()> {
    let target = PlayerState::queued(mode);
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    for _ in 0..5 {
        match queue.get_player_state(player_id).await? {
            None => {
                if queue.try_acquire_player_state(player_id, &target).await? {
                    return Ok(());
                }
            }
            Some(value) if value == target => return Ok(()),
            Some(value) => match PlayerState::parse(&value) {
                Some(PlayerState::Room(room_id)) if state.room_manager.exists(room_id).await => {
                    return Err(AppError::PlayerAlreadyInRoom);
                }
                Some(PlayerState::Queued(_)) => return Err(AppError::AlreadyInQueue),
                _ => {
                    queue.release_player_state(player_id, &value).await?;
                }
            },
        }
    }
    Err(AppError::AlreadyInQueue)
}

/// Acquire `room:<id>`, leaving any matchmaking queue first. Rejects when the
/// player already belongs to another live room.
async fn claim_room_state(state: &AppState, player_id: Uuid, room_id: Uuid) -> AppResult<()> {
    let target = PlayerState::in_room(room_id);
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    for _ in 0..5 {
        match queue.get_player_state(player_id).await? {
            None => {
                if queue.try_acquire_player_state(player_id, &target).await? {
                    return Ok(());
                }
            }
            Some(value) if value == target => return Ok(()),
            Some(value) => match PlayerState::parse(&value) {
                Some(PlayerState::Room(other)) if state.room_manager.exists(other).await => {
                    return Err(AppError::PlayerAlreadyInRoom);
                }
                Some(PlayerState::Queued(mode)) => {
                    // A private room takes precedence over the queue.
                    queue.dequeue(&mode, player_id).await?;
                    queue.release_player_state(player_id, &value).await?;
                }
                _ => {
                    queue.release_player_state(player_id, &value).await?;
                }
            },
        }
    }
    Err(AppError::PlayerAlreadyInRoom)
}

async fn release_room_state(state: &AppState, player_id: Uuid, room_id: Uuid) {
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    let _ = queue
        .release_player_state(player_id, &PlayerState::in_room(room_id))
        .await;
}

/// Create a room and reserve one seat per queued player. Seats are claimed
/// when each player sends `join_room`; unclaimed seats become bots after the
/// claim timeout.
async fn start_room(state: &AppState, spec: ModeSpec, players: &[Uuid]) -> AppResult<FormedMatch> {
    if state.room_manager.count().await >= state.config.max_rooms {
        return Err(AppError::ServerBusy);
    }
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
        queue
            .set_player_state(*player_id, &PlayerState::in_room(room_id))
            .await?;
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

    // 10 queue joins per minute per player.
    let mut limiter = RateLimiter::new(state.redis.clone());
    if !limiter.hit(&format!("queue:{player_id}"), 10, 60).await? {
        return Err(AppError::RateLimited);
    }

    claim_queue_state(state, player_id, mode_key).await?;

    let mut queue = MatchmakingQueue::new(state.redis.clone());
    if let Err(error) = queue.enqueue(mode_key, player_id, username).await {
        let _ = queue
            .release_player_state(player_id, &PlayerState::queued(mode_key))
            .await;
        return Err(error);
    }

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
    queue.dequeue(mode_key, player_id).await?;
    queue
        .release_player_state(player_id, &PlayerState::queued(mode_key))
        .await?;
    Ok(())
}

/// Detach a player from a room: the seat becomes a bot (the room shuts down
/// when no humans remain), the roster entry is dropped and the assignment is
/// released. Idempotent, so callers can use it defensively.
pub async fn leave_room(state: &AppState, player_id: Uuid, room_id: Uuid) {
    // Detach from the roster and the assignment first: the room's cleanup
    // pushes game_over to roster players and closes their registry entry,
    // which would tear down a socket that is merely leaving.
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    let _ = queue.remove_room_player(room_id, player_id).await;
    let _ = queue
        .release_player_state(player_id, &PlayerState::in_room(room_id))
        .await;
    if let Ok(handle) = state.room_manager.get(room_id).await {
        let _ = handle.leave(player_id).await;
    }
}

pub async fn leave_all_queues(state: &AppState, player_id: Uuid) -> AppResult<()> {
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    queue.dequeue_all(player_id).await?;
    if let Some(value) = queue.get_player_state(player_id).await?
        && matches!(PlayerState::parse(&value), Some(PlayerState::Queued(_)))
    {
        queue.release_player_state(player_id, &value).await?;
    }
    Ok(())
}

/// Generate an 8-char invite code using an unambiguous alphabet and
/// rejection sampling (no modulo bias).
fn invite_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    const LEN: usize = 8;
    let limit = 256 - (256 % ALPHABET.len());
    let mut code = String::with_capacity(LEN);
    while code.len() < LEN {
        for byte in Uuid::new_v4().as_bytes() {
            let value = *byte as usize;
            if value >= limit {
                continue; // reject to keep the distribution uniform
            }
            code.push(ALPHABET[value % ALPHABET.len()] as char);
            if code.len() == LEN {
                break;
            }
        }
    }
    code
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

    // 5 private rooms per minute per player.
    let mut limiter = RateLimiter::new(state.redis.clone());
    if !limiter.hit(&format!("private:{host_id}"), 5, 60).await? {
        return Err(AppError::RateLimited);
    }
    if state.room_manager.count().await >= state.config.max_rooms {
        return Err(AppError::ServerBusy);
    }

    let required = required_players(state, spec);
    let room_id = Uuid::new_v4();
    claim_room_state(state, host_id, room_id).await?;

    let code = match allocate_invite(state, room_id).await {
        Ok(code) => code,
        Err(error) => {
            release_room_state(state, host_id, room_id).await;
            return Err(error);
        }
    };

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

    if let Err(error) = handle.join(host_id, host_name.to_string()).await {
        release_room_state(state, host_id, room_id).await;
        let _ = handle.shutdown().await;
        return Err(error);
    }

    let mut queue = MatchmakingQueue::new(state.redis.clone());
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
    conn_id: u64,
) -> AppResult<Uuid> {
    let code = code.to_uppercase();
    let mut queue = MatchmakingQueue::new(state.redis.clone());

    let Some(room_id) = queue.get_invite(&code).await? else {
        // 5 failed code attempts per 10 minutes per player.
        let mut limiter = RateLimiter::new(state.redis.clone());
        if !limiter
            .hit(&format!("invite-fail:{player_id}"), 5, 600)
            .await?
        {
            return Err(AppError::RateLimited);
        }
        return Err(AppError::RoomNotFound(code));
    };

    claim_room_state(state, player_id, room_id).await?;

    let handle = match state.room_manager.get(room_id).await {
        Ok(handle) => handle,
        Err(error) => {
            release_room_state(state, player_id, room_id).await;
            return Err(error);
        }
    };
    if let Err(error) = handle
        .join_invited_connection(player_id, username.to_string(), conn_id)
        .await
    {
        release_room_state(state, player_id, room_id).await;
        return Err(error);
    }

    queue.add_room_player(room_id, player_id).await?;

    // A successful join clears earlier failed attempts.
    RateLimiter::new(state.redis.clone())
        .reset(&format!("invite-fail:{player_id}"))
        .await?;
    Ok(room_id)
}

pub(crate) async fn fill_timed_out_mode(state: &AppState, mode_key: &str) -> AppResult<()> {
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
    let formed = start_room(state, spec, &players).await?;
    // Fewer humans than seats: the timeout started the match anyway, so fill
    // the unreserved seats with bots (reserved humans keep their chance).
    if let Ok(handle) = state.room_manager.get(formed.room_id).await {
        let _ = handle.fill_bot_seats().await;
    }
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
