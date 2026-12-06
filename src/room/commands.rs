use uuid::Uuid;

/// One-button input from a player.
#[derive(Debug, Clone, Copy)]
pub struct PlayerInput {
    pub player_id: Uuid,
    pub button: bool,
    /// Increments on every press edge, client-side.
    pub press_seq: u32,
}

/// All commands the room actor can receive via its channel.
#[derive(Debug)]
pub enum RoomCommand {
    PlayerJoin {
        player_id: Uuid,
        username: String,
    },
    PlayerInput(PlayerInput),
    PlayerDisconnect {
        player_id: Uuid,
    },
    PlayerReconnect {
        player_id: Uuid,
    },
    StartCountdown,
    Shutdown,
}
