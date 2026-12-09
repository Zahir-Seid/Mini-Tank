use tokio::sync::oneshot;
use uuid::Uuid;

use crate::error::AppError;
use minitank_core::protocol::snapshot::RoomStateDto;

/// All commands the room actor can receive via its channel.
#[derive(Debug)]
pub enum RoomCommand {
    /// Leave the room: the tank becomes a bot and the room shuts down when no
    /// humans remain.
    LeaveRoom {
        player_id: Uuid,
        reply: oneshot::Sender<Result<(), AppError>>,
    },
    /// Attach a player to a seat. The reply tells the gateway whether the
    /// socket may attach to the room's snapshot stream. `via_invite` marks a
    /// join already authorized by an invite code (private rooms). `conn_id` is
    /// the monotonic socket id; commands from an older socket are ignored.
    Join {
        player_id: Uuid,
        username: String,
        via_invite: bool,
        conn_id: u64,
        reply: oneshot::Sender<Result<(), AppError>>,
    },
    /// Attach a reconnecting socket without double-claiming: if the player is
    /// already seated, record the connection id (the caller then sends
    /// `room_state` and `Reconnect`); if the player only holds a matchmaking
    /// reservation, claim it and seat them. `claimed` is true when a
    /// reservation was consumed.
    ClaimSeat {
        player_id: Uuid,
        username: String,
        conn_id: u64,
        reply: oneshot::Sender<Result<bool, AppError>>,
    },
    /// Fill seats not held by a pending human reservation with bots and
    /// start the countdown if the room is full. Used after a matchmaking
    /// timeout, when fewer humans are waiting than the mode requires.
    FillBotSeats,
    /// Seat a server-controlled tank (timeout filler / host start).
    /// Host-only: fill empty seats with bots and start the countdown.
    StartRoom {
        player_id: Uuid,
        reply: oneshot::Sender<Result<(), AppError>>,
    },
    Input {
        player_id: Uuid,
        button: bool,
        /// Increments on every press edge, client-side.
        press_seq: u32,
    },
    Disconnect {
        player_id: Uuid,
        conn_id: u64,
    },
    Reconnect {
        player_id: Uuid,
        conn_id: u64,
    },
    Rematch {
        player_id: Uuid,
        reply: oneshot::Sender<Result<(), AppError>>,
    },
    Chat {
        player_id: Uuid,
        content: String,
        reply: oneshot::Sender<Result<(), AppError>>,
    },
    Shutdown,
    /// Internal: return the static room data once, for the joining client.
    RequestRoomState {
        reply: oneshot::Sender<RoomStateDto>,
    },
}
