use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;
use tracing::info;

use crate::AppState;
use crate::error::{AppError, AppResult};
use crate::room::actor::{RoomConfig, spawn_room};
use crate::game::state::GameMode;
use super::queue::MatchmakingQueue;

// -------------------------------------------------------
// Mode helpers
// -------------------------------------------------------

fn parse_mode(mode: &str) -> AppResult<(GameMode, usize)> {
    match mode {
        "classic_2" => Ok((GameMode::Classic, 2)),
        "classic_3" => Ok((GameMode::Classic, 3)),
        "classic_4" => Ok((GameMode::Classic, 4)),
        "ctf_2v2" => Ok((GameMode::Ctf, 4)),
        "ctf_3v3" => Ok((GameMode::Ctf, 6)),
        _ => Err(AppError::InvalidGameMode),
    }
}

// -------------------------------------------------------
// Request / Response types
// -------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct JoinQueueRequest {
    pub player_id: Uuid,
    pub mode: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct JoinQueueResponse {
    pub queued: bool,
    pub mode: String,
    /// Set if a match was found immediately
    pub match_found: Option<MatchFoundInfo>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MatchFoundInfo {
    pub room_id: Uuid,
    pub player_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LeaveQueueRequest {
    pub player_id: Uuid,
    pub mode: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LeaveQueueResponse {
    pub removed: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreatePrivateRoomRequest {
    pub player_id: Uuid,
    pub mode: String,
    pub map_id: u8,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreatePrivateRoomResponse {
    pub room_id: Uuid,
    pub invite_code: String,
}

// -------------------------------------------------------
// Handlers
// -------------------------------------------------------

/// Join matchmaking queue. Returns match info if enough players are waiting.
#[utoipa::path(
    post,
    path = "/matchmaking/join",
    tag = "matchmaking",
    request_body = JoinQueueRequest,
    responses(
        (status = 200, description = "Joined queue or match found", body = JoinQueueResponse),
        (status = 400, description = "Invalid game mode"),
        (status = 409, description = "Already in queue"),
    )
)]
pub async fn join_queue(
    State(state): State<AppState>,
    Json(body): Json<JoinQueueRequest>,
) -> AppResult<Json<JoinQueueResponse>> {
    let (game_mode, required_players) = parse_mode(&body.mode)?;

    let mut queue = MatchmakingQueue::new(state.redis.clone());

    // Enqueue player
    queue.enqueue(&body.mode, body.player_id).await?;

    // Try to form a group immediately
    if let Some(players) = queue.try_pop_group(&body.mode, required_players).await? {
        let room_id = Uuid::new_v4();

        let room_config = RoomConfig {
            room_id,
            mode: game_mode,
            map_id: 1, // default map — will be selectable later
            max_players: required_players,
            reconnect_window_secs: state.config.reconnect_window_secs,
        };

        let (cmd_tx, _broadcast_rx) = spawn_room(
            room_config,
            state.config.clone(),
            state.room_manager.clone(),
        );

        // Register room handle
        let handle = crate::room::handle::RoomHandle::new(room_id, cmd_tx);
        state.room_manager.register(handle).await;

        // Record room assignment for each player in Redis
        for &pid in &players {
            queue.set_player_room(pid, room_id).await?;
        }

        // Send join command for each player
        let room_handle = state.room_manager.get(room_id).await?;
        for pid in &players {
            // Username lookup will come from DB in future
            room_handle.player_join(*pid, pid.to_string()).await?;
        }

        // Start countdown
        room_handle.start_countdown().await?;

        info!(
            room_id = %room_id,
            players = ?players,
            mode = %body.mode,
            "Match found — room created"
        );

        return Ok(Json(JoinQueueResponse {
            queued: true,
            mode: body.mode,
            match_found: Some(MatchFoundInfo { room_id, player_ids: players }),
        }));
    }

    info!(
        player_id = %body.player_id,
        mode = %body.mode,
        "Player queued — waiting for match"
    );

    Ok(Json(JoinQueueResponse {
        queued: true,
        mode: body.mode,
        match_found: None,
    }))
}

/// Leave matchmaking queue
#[utoipa::path(
    post,
    path = "/matchmaking/leave",
    tag = "matchmaking",
    request_body = LeaveQueueRequest,
    responses(
        (status = 200, description = "Removed from queue", body = LeaveQueueResponse),
        (status = 400, description = "Invalid mode"),
    )
)]
pub async fn leave_queue(
    State(state): State<AppState>,
    Json(body): Json<LeaveQueueRequest>,
) -> AppResult<Json<LeaveQueueResponse>> {
    let mut queue = MatchmakingQueue::new(state.redis.clone());
    queue.dequeue(&body.mode, body.player_id).await?;

    Ok(Json(LeaveQueueResponse { removed: true }))
}

/// Create a private room with an invite code
#[utoipa::path(
    post,
    path = "/matchmaking/private",
    tag = "matchmaking",
    request_body = CreatePrivateRoomRequest,
    responses(
        (status = 200, description = "Private room created", body = CreatePrivateRoomResponse),
        (status = 400, description = "Invalid mode or map"),
    )
)]
pub async fn create_private_room(
    State(state): State<AppState>,
    Json(body): Json<CreatePrivateRoomRequest>,
) -> AppResult<Json<CreatePrivateRoomResponse>> {
    let (game_mode, max_players) = parse_mode(&body.mode)?;

    let room_id = Uuid::new_v4();
    // Invite code: first 8 chars of room UUID uppercased
    let invite_code = room_id.to_string()[..8].to_uppercase();

    let room_config = RoomConfig {
        room_id,
        mode: game_mode,
        map_id: body.map_id,
        max_players,
        reconnect_window_secs: state.config.reconnect_window_secs,
    };

    let (cmd_tx, _broadcast_rx) = spawn_room(
        room_config,
        state.config.clone(),
        state.room_manager.clone(),
    );

    let handle = crate::room::handle::RoomHandle::new(room_id, cmd_tx);
    state.room_manager.register(handle).await;

    // Store invite code → room_id mapping in Redis
    let mut redis = state.redis.clone();
    redis::cmd("SET")
        .arg(format!("invite:{}", invite_code))
        .arg(room_id.to_string())
        .arg("EX")
        .arg(3600u64)
        .query_async::<String>(&mut redis)
        .await
        .map_err(AppError::Redis)?;

    info!(
        room_id = %room_id,
        invite_code = %invite_code,
        "Private room created"
    );

    Ok(Json(CreatePrivateRoomResponse { room_id, invite_code }))
}