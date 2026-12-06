use tokio::sync::mpsc;
use uuid::Uuid;
use crate::error::{AppError, AppResult};
use super::commands::{RoomCommand, PlayerInput};

/// Cheap to clone — just wraps the channel sender
#[derive(Clone)]
pub struct RoomHandle {
    pub room_id: Uuid,
    pub sender: mpsc::Sender<RoomCommand>,
}

impl RoomHandle {
    pub fn new(room_id: Uuid, sender: mpsc::Sender<RoomCommand>) -> Self {
        Self { room_id, sender }
    }

    async fn send(&self, cmd: RoomCommand) -> AppResult<()> {
        self.sender.send(cmd).await.map_err(|_| {
            AppError::RoomNotFound(self.room_id.to_string())
        })
    }

    pub async fn player_join(&self, player_id: Uuid, username: String) -> AppResult<()> {
        self.send(RoomCommand::PlayerJoin { player_id, username }).await
    }

    pub async fn player_input(&self, input: PlayerInput) -> AppResult<()> {
        self.send(RoomCommand::PlayerInput(input)).await
    }

    pub async fn player_disconnect(&self, player_id: Uuid) -> AppResult<()> {
        self.send(RoomCommand::PlayerDisconnect { player_id }).await
    }

    pub async fn player_reconnect(&self, player_id: Uuid) -> AppResult<()> {
        self.send(RoomCommand::PlayerReconnect { player_id }).await
    }

    pub async fn start_countdown(&self) -> AppResult<()> {
        self.send(RoomCommand::StartCountdown).await
    }

    pub async fn shutdown(&self) -> AppResult<()> {
        self.send(RoomCommand::Shutdown).await
    }
}