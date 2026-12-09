use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::protocol::snapshot::{RoomStateDto, SnapshotDto};
use crate::sim::phase::RoundWinner;

/// Current wire protocol version.
pub const PROTOCOL_VERSION: u8 = 2;

/// Every message from client must have version + type
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct InboundEnvelope {
    /// Protocol version — reject if mismatch
    pub v: u8,
    #[serde(flatten)]
    pub payload: ClientMessage,
}

/// Messages the client sends to the server
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Attach this WebSocket to a room and subscribe to its snapshots.
    JoinRoom { room_id: Uuid },
    /// Leave the current room. The seat becomes a bot and the room shuts
    /// down when no humans remain.
    LeaveRoom,
    /// Player input. One button for the whole tank.
    Input {
        button: bool,
        /// Increments on every press edge (client-side).
        press_seq: u32,
    },
    /// Join matchmaking queue
    MatchmakingJoin {
        mode: String, // "classic_2" | "classic_3" | "classic_4" | "ctf_2v2" | "ctf_3v3"
    },
    /// Leave matchmaking queue
    MatchmakingLeave,
    /// Create a private room
    CreatePrivateRoom { mode: String, map_id: u8 },
    /// Join a private room via invite code
    JoinPrivateRoom { invite_code: String },
    /// Vote to restart the match after it ends
    Rematch,
    /// Host-only: fill empty seats with bots and start the countdown early.
    StartRoom,
    /// Chat message within the room
    ChatMessage { content: String },
    /// Ping for latency measurement
    Ping { client_time: u64 },
}

/// Messages the server sends to clients
// Protocol messages are short-lived; boxing the room payload would reshape
// every match arm for a marginal memory win.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// Static room data, sent exactly once when the client joins.
    RoomState { v: u8, state: RoomStateDto },
    /// Dynamic game state, sent every tick.
    Snapshot { v: u8, snapshot: SnapshotDto },
    /// Matchmaking found a game
    MatchFound { room_id: Uuid, countdown_secs: u8 },
    /// Private room created
    RoomCreated { room_id: Uuid, invite_code: String },
    /// Another player sent a chat message
    ChatMessage {
        player_id: Uuid,
        username: String,
        content: String,
    },
    /// Pong response
    Pong { client_time: u64, server_time: u64 },
    /// Generic error to client
    Error { code: u16, message: String },
    /// Player joined the room
    PlayerJoined { player_id: Uuid, username: String },
    /// Player left / disconnected
    PlayerLeft { player_id: Uuid },
    /// Player reconnected to an existing room
    PlayerReconnect { player_id: Uuid },
    /// The whole match finished. Round results are only sent as snapshot
    /// events (`round_over`), not as a separate message.
    MatchOver { winner: RoundWinner },
    /// Game over (kept for backwards compatibility)
    GameOver { winner_team: Option<u8> },
}

impl ServerMessage {
    /// JSON encoding for the wire. Requires the `json` feature; the server
    /// enables it, while the pure simulation does not need it.
    #[cfg(feature = "json")]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| {
            r#"{"type":"error","code":500,"message":"serialization failed"}"#.to_string()
        })
    }

    pub fn error(code: u16, message: impl Into<String>) -> Self {
        ServerMessage::Error {
            code,
            message: message.into(),
        }
    }
}
