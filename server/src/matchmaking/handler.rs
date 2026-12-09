use axum::{Extension, Json, extract::State};
use serde::{Deserialize, Serialize};
use tracing::info;
use utoipa::ToSchema;
use uuid::Uuid;

use super::service;
use crate::AppState;
use crate::auth::jwt::Claims;
use crate::error::AppResult;

// -------------------------------------------------------
// Request / Response types
// -------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct JoinQueueRequest {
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
    pub mode: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LeaveQueueResponse {
    pub removed: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreatePrivateRoomRequest {
    pub mode: String,
    pub map_id: u8,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreatePrivateRoomResponse {
    pub room_id: Uuid,
    pub invite_code: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct JoinPrivateRoomRequest {
    pub invite_code: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct JoinPrivateRoomResponse {
    pub room_id: Uuid,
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
    Extension(claims): Extension<Claims>,
    Json(body): Json<JoinQueueRequest>,
) -> AppResult<Json<JoinQueueResponse>> {
    let player_id = claims.player_id()?;
    let outcome = service::join_queue(&state, player_id, &claims.username, &body.mode).await?;

    let match_found = outcome.match_found.map(|formed| MatchFoundInfo {
        room_id: formed.room_id,
        player_ids: formed.players,
    });
    if let Some(found) = &match_found {
        info!(room_id = %found.room_id, player_id = %player_id, "Match found from HTTP");
    }

    Ok(Json(JoinQueueResponse {
        queued: outcome.queued,
        mode: body.mode,
        match_found,
    }))
}

/// Remove the caller from the matchmaking queue (HTTP).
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
    Extension(claims): Extension<Claims>,
    Json(body): Json<LeaveQueueRequest>,
) -> AppResult<Json<LeaveQueueResponse>> {
    let player_id = claims.player_id()?;
    service::leave_queue(&state, player_id, &body.mode).await?;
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
    Extension(claims): Extension<Claims>,
    Json(body): Json<CreatePrivateRoomRequest>,
) -> AppResult<Json<CreatePrivateRoomResponse>> {
    let player_id = claims.player_id()?;
    let (room_id, invite_code) =
        service::create_private_room(&state, player_id, &claims.username, &body.mode, body.map_id)
            .await?;

    Ok(Json(CreatePrivateRoomResponse {
        room_id,
        invite_code,
    }))
}

/// Join a private room by invite code
#[utoipa::path(
    post,
    path = "/matchmaking/private/join",
    tag = "matchmaking",
    request_body = JoinPrivateRoomRequest,
    responses(
        (status = 200, description = "Joined private room", body = JoinPrivateRoomResponse),
        (status = 404, description = "Invite code not found"),
    )
)]
pub async fn join_private_room(
    State(state): State<AppState>,
    Extension(claims): Extension<Claims>,
    Json(body): Json<JoinPrivateRoomRequest>,
) -> AppResult<Json<JoinPrivateRoomResponse>> {
    let player_id = claims.player_id()?;
    let room_id =
        service::join_private_room(&state, player_id, &claims.username, &body.invite_code, 0)
            .await?;
    Ok(Json(JoinPrivateRoomResponse { room_id }))
}
