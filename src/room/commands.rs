use tokio::sync::oneshot;
use uuid::Uuid;

use crate::game::snapshot::RoomStateDto;

/// All commands the room actor can receive via its channel.
#[derive(Debug)]
pub enum RoomCommand {
    Join {
        player_id: Uuid,
        username: String,
    },
    /// Seat a server-controlled tank (timeout filler).
    AddBot {
        player_id: Uuid,
        username: String,
    },
    Input {
        player_id: Uuid,
        button: bool,
        /// Increments on every press edge, client-side.
        press_seq: u32,
    },
    Disconnect {
        player_id: Uuid,
    },
    Reconnect {
        player_id: Uuid,
    },
    Rematch {
        player_id: Uuid,
    },
    Chat {
        player_id: Uuid,
        content: String,
    },
    Shutdown,
    /// Internal: return the static room data once, for the joining client.
    RequestRoomState {
        reply: oneshot::Sender<RoomStateDto>,
    },
}
