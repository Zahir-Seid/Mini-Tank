use std::time::{SystemTime, UNIX_EPOCH};
use tracing::warn;
use uuid::Uuid;

use crate::AppState;
use crate::room::commands::PlayerInput;
use super::messages::{ClientMessage, ServerMessage};

/// Routes a parsed client message to the appropriate action
/// Returns an optional ServerMessage to send back immediately
pub async fn route(
    state: &AppState,
    player_id: Uuid,
    room_id: Option<Uuid>,
    msg: ClientMessage,
) -> Option<ServerMessage> {
    match msg {
        ClientMessage::Ping { client_time } => {
            let server_time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            Some(ServerMessage::Pong { client_time, server_time })
        }

        ClientMessage::Input {
            button,
            press_seq,
        } => {
            let Some(room_id) = room_id else {
                return Some(ServerMessage::error(400, "Not in a room"));
            };

            let handle = match state.room_manager.get(room_id).await {
                Ok(h) => h,
                Err(_) => {
                    warn!(player_id = %player_id, "Input received but room not found");
                    return Some(ServerMessage::error(404, "Room not found"));
                }
            };

            let input = PlayerInput {
                player_id,
                button,
                press_seq,
            };

            if let Err(e) = handle.player_input(input).await {
                warn!(error = %e, "Failed to send input to room");
            }

            None // snapshot is broadcast by room actor, no immediate reply needed
        }

        ClientMessage::ChatMessage { content } => {
            // Truncate to prevent abuse
            let content = content.chars().take(200).collect::<String>();

            // In a full implementation we'd look up username from state
            // For now broadcast is handled at the room level
            // This is a placeholder — chat routing will be expanded in matchmaking module
            warn!(player_id = %player_id, "Chat routing not yet implemented");
            let _ = content;
            None
        }

        // Matchmaking and room creation are handled by the matchmaking module
        // These are acknowledged here but delegated
        ClientMessage::MatchmakingJoin { .. }
        | ClientMessage::MatchmakingLeave
        | ClientMessage::CreatePrivateRoom { .. }
        | ClientMessage::JoinPrivateRoom { .. } => {
            // Will be wired up when matchmaking module is built
            Some(ServerMessage::error(501, "Not yet implemented"))
        }
    }
}