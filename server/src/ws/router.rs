use std::time::{SystemTime, UNIX_EPOCH};
use tracing::warn;
use uuid::Uuid;

use crate::AppState;
use crate::error::AppError;
use crate::matchmaking::service;

use minitank_core::protocol::messages::{ClientMessage, ServerMessage};

/// Map an application error to the numeric code carried in `ServerMessage::error`.
pub(crate) fn ws_error_code(error: &AppError) -> u16 {
    match error {
        AppError::RoomNotFound(_) => 404,
        AppError::RoomFull | AppError::PlayerAlreadyInRoom | AppError::InvalidState => 409,
        AppError::Unauthorized => 403,
        AppError::MissingAuth | AppError::TokenExpired | AppError::InvalidToken => 401,
        AppError::RateLimited => 429,
        AppError::ServerBusy => 503,
        _ => 400,
    }
}

/// Routes a parsed client message to the appropriate action.
/// Returns an optional `ServerMessage` to send back immediately.
///
/// `JoinRoom` and `JoinPrivateRoom` are handled by the gateway because they
/// must also install the snapshot subscription and update the connection's
/// current room.
pub async fn route(
    state: &AppState,
    player_id: Uuid,
    username: &str,
    room_id: Option<Uuid>,
    msg: ClientMessage,
) -> Option<ServerMessage> {
    match msg {
        ClientMessage::Ping { client_time } => {
            let server_time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            Some(ServerMessage::Pong {
                client_time,
                server_time,
            })
        }

        ClientMessage::Input { button, press_seq } => {
            let Some(room_id) = room_id else {
                return Some(ServerMessage::error(400, "Not in a room"));
            };

            let handle = match state.room_manager.get(room_id).await {
                Ok(handle) => handle,
                Err(_) => {
                    warn!(player_id = %player_id, "Input received but room not found");
                    return Some(ServerMessage::error(404, "Room not found"));
                }
            };

            if let Err(error) = handle.input(player_id, button, press_seq).await {
                warn!(error = %error, "Failed to send input to room");
            }

            None // snapshot is broadcast by the room actor
        }

        ClientMessage::ChatMessage { content } => {
            let Some(room_id) = room_id else {
                return Some(ServerMessage::error(400, "Not in a room"));
            };
            let handle = match state.room_manager.get(room_id).await {
                Ok(handle) => handle,
                Err(_) => return Some(ServerMessage::error(404, "Room not found")),
            };
            let content: String = content.chars().take(200).collect();
            if let Err(error) = handle.chat(player_id, content).await {
                warn!(error = %error, "Failed to send chat to room");
                return Some(ServerMessage::error(
                    ws_error_code(&error),
                    error.to_string(),
                ));
            }
            None
        }

        ClientMessage::Rematch => {
            let Some(room_id) = room_id else {
                return Some(ServerMessage::error(400, "Not in a room"));
            };
            let handle = match state.room_manager.get(room_id).await {
                Ok(handle) => handle,
                Err(_) => return Some(ServerMessage::error(404, "Room not found")),
            };
            if let Err(error) = handle.rematch(player_id).await {
                warn!(error = %error, "Failed to send rematch vote");
                return Some(ServerMessage::error(
                    ws_error_code(&error),
                    error.to_string(),
                ));
            }
            None
        }

        ClientMessage::StartRoom => {
            let Some(room_id) = room_id else {
                return Some(ServerMessage::error(400, "Not in a room"));
            };
            let handle = match state.room_manager.get(room_id).await {
                Ok(handle) => handle,
                Err(_) => return Some(ServerMessage::error(404, "Room not found")),
            };
            if let Err(error) = handle.start_room(player_id).await {
                warn!(error = %error, "Failed to start room");
                return Some(ServerMessage::error(
                    ws_error_code(&error),
                    error.to_string(),
                ));
            }
            None
        }

        ClientMessage::MatchmakingJoin { mode } => {
            match crate::matchmaking::service::join_queue(state, player_id, username, &mode).await {
                Ok(_) => None, // match_found is pushed through the registry
                Err(error) => Some(ServerMessage::error(400, error.to_string())),
            }
        }

        ClientMessage::MatchmakingLeave => {
            match crate::matchmaking::service::leave_all_queues(state, player_id).await {
                Ok(()) => None,
                Err(error) => Some(ServerMessage::error(500, error.to_string())),
            }
        }

        ClientMessage::CreatePrivateRoom { mode, map_id } => {
            // Creating a room means leaving the current one first, so a
            // restart cannot get stuck on a leftover assignment.
            if let Some(room_id) = room_id {
                service::leave_room(state, player_id, room_id).await;
            }
            match service::create_private_room(state, player_id, username, &mode, map_id).await {
                Ok((room_id, invite_code)) => Some(ServerMessage::RoomCreated {
                    room_id,
                    invite_code,
                }),
                Err(error) => Some(ServerMessage::error(
                    ws_error_code(&error),
                    error.to_string(),
                )),
            }
        }

        // Handled by the gateway (needs the snapshot subscription).
        ClientMessage::JoinRoom { .. }
        | ClientMessage::JoinPrivateRoom { .. }
        | ClientMessage::LeaveRoom => Some(ServerMessage::error(400, "Handled by gateway only")),
    }
}
