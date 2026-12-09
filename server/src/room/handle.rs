use tokio::sync::{broadcast, mpsc, oneshot};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use minitank_core::protocol::snapshot::RoomStateDto;

use super::commands::RoomCommand;

/// Cheap to clone — wraps the command sender and the snapshot broadcaster.
#[derive(Clone)]
pub struct RoomHandle {
    pub room_id: Uuid,
    sender: mpsc::Sender<RoomCommand>,
    broadcast_tx: broadcast::Sender<String>,
}

impl RoomHandle {
    pub fn new(
        room_id: Uuid,
        sender: mpsc::Sender<RoomCommand>,
        broadcast_tx: broadcast::Sender<String>,
    ) -> Self {
        Self {
            room_id,
            sender,
            broadcast_tx,
        }
    }

    /// Subscribe to the room's per-tick snapshot stream.
    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.broadcast_tx.subscribe()
    }

    /// True once the actor's command channel is gone (the task exited or was
    /// aborted). The registry can then stop treating this handle as live.
    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    async fn send(&self, cmd: RoomCommand) -> AppResult<()> {
        self.sender
            .send(cmd)
            .await
            .map_err(|_| AppError::RoomNotFound(self.room_id.to_string()))
    }

    /// Attach a player to the room. Fails when the room is full, the player is
    /// not invited, or the actor is gone.
    pub async fn join(&self, player_id: Uuid, username: String) -> AppResult<()> {
        self.join_with(player_id, username, false, 0).await
    }

    /// Attach a player whose invite code was already validated.
    pub async fn join_invited(&self, player_id: Uuid, username: String) -> AppResult<()> {
        self.join_with(player_id, username, true, 0).await
    }

    /// Attach a WebSocket connection to the room. `conn_id` orders competing
    /// commands from the same player: an older socket cannot seat or detach a
    /// newer one.
    pub async fn join_connection(
        &self,
        player_id: Uuid,
        username: String,
        conn_id: u64,
    ) -> AppResult<()> {
        self.join_with(player_id, username, false, conn_id).await
    }

    /// Like [`join_invited`](Self::join_invited) but carrying the connection id.
    pub async fn join_invited_connection(
        &self,
        player_id: Uuid,
        username: String,
        conn_id: u64,
    ) -> AppResult<()> {
        self.join_with(player_id, username, true, conn_id).await
    }

    async fn join_with(
        &self,
        player_id: Uuid,
        username: String,
        via_invite: bool,
        conn_id: u64,
    ) -> AppResult<()> {
        let (reply, rx) = oneshot::channel();
        self.send(RoomCommand::Join {
            player_id,
            username,
            via_invite,
            conn_id,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| AppError::RoomNotFound(self.room_id.to_string()))?
    }

    /// Leave the room; the seat becomes a bot.
    pub async fn leave(&self, player_id: Uuid) -> AppResult<()> {
        let (reply, rx) = oneshot::channel();
        self.send(RoomCommand::LeaveRoom { player_id, reply })
            .await?;
        rx.await
            .map_err(|_| AppError::RoomNotFound(self.room_id.to_string()))?
    }

    /// Fill unreserved seats with bots after a matchmaking timeout.
    pub async fn fill_bot_seats(&self) -> AppResult<()> {
        self.send(RoomCommand::FillBotSeats).await
    }

    /// Host-only early start for private rooms.
    pub async fn start_room(&self, player_id: Uuid) -> AppResult<()> {
        let (reply, rx) = oneshot::channel();
        self.send(RoomCommand::StartRoom { player_id, reply })
            .await?;
        rx.await
            .map_err(|_| AppError::RoomNotFound(self.room_id.to_string()))?
    }

    pub async fn input(&self, player_id: Uuid, button: bool, press_seq: u32) -> AppResult<()> {
        self.send(RoomCommand::Input {
            player_id,
            button,
            press_seq,
        })
        .await
    }

    pub async fn disconnect(&self, player_id: Uuid, conn_id: u64) -> AppResult<()> {
        self.send(RoomCommand::Disconnect { player_id, conn_id })
            .await
    }

    /// Claim a reservation (or accept a newer socket for an existing seat)
    /// when a connection re-attaches. Returns true if a reservation was
    /// consumed and the player was just seated.
    pub async fn claim_seat(
        &self,
        player_id: Uuid,
        username: String,
        conn_id: u64,
    ) -> AppResult<bool> {
        let (reply, rx) = oneshot::channel();
        self.send(RoomCommand::ClaimSeat {
            player_id,
            username,
            conn_id,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| AppError::RoomNotFound(self.room_id.to_string()))?
    }

    pub async fn reconnect(&self, player_id: Uuid, conn_id: u64) -> AppResult<()> {
        self.send(RoomCommand::Reconnect { player_id, conn_id })
            .await
    }

    pub async fn rematch(&self, player_id: Uuid) -> AppResult<()> {
        let (reply, rx) = oneshot::channel();
        self.send(RoomCommand::Rematch { player_id, reply }).await?;
        rx.await
            .map_err(|_| AppError::RoomNotFound(self.room_id.to_string()))?
    }

    pub async fn chat(&self, player_id: Uuid, content: String) -> AppResult<()> {
        let (reply, rx) = oneshot::channel();
        self.send(RoomCommand::Chat {
            player_id,
            content,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| AppError::RoomNotFound(self.room_id.to_string()))?
    }

    /// Fetch the static room state (map, mode, roster, tuning) once.
    pub async fn room_state(&self) -> AppResult<RoomStateDto> {
        let (reply, rx) = oneshot::channel();
        self.send(RoomCommand::RequestRoomState { reply }).await?;
        rx.await
            .map_err(|_| AppError::RoomNotFound(self.room_id.to_string()))
    }

    pub async fn shutdown(&self) -> AppResult<()> {
        self.send(RoomCommand::Shutdown).await
    }
}
