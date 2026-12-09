//! Wire types for MiniTank protocol v2, limited to what the M0 spike uses.
//!
//! Field names and enum shapes follow `docs/protocol.md`. Unknown server
//! fields and unknown message types are ignored, so this stays a spike-only
//! subset rather than a full mirror of the server DTOs.

use serde::{Deserialize, Serialize};

/// Protocol version carried by every client message.
pub const PROTOCOL_VERSION: u8 = 2;

// ---------------------------------------------------------------
// Client -> server
// ---------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    MatchmakingJoin { mode: String },
    MatchmakingLeave,
    JoinRoom { room_id: String },
    Input { button: bool, press_seq: u32 },
    Ping { client_time: u64 },
}

/// Client messages are wrapped in an envelope carrying `v`.
#[derive(Serialize)]
struct Envelope<'a> {
    v: u8,
    #[serde(flatten)]
    msg: &'a ClientMsg,
}

impl ClientMsg {
    pub fn to_json(&self) -> String {
        serde_json::to_string(&Envelope {
            v: PROTOCOL_VERSION,
            msg: self,
        })
        .expect("client message serialization cannot fail")
    }
}

// ---------------------------------------------------------------
// Server -> client
// ---------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    RoomState {
        v: u8,
        state: RoomState,
    },
    Snapshot {
        v: u8,
        snapshot: Snapshot,
    },
    MatchFound {
        room_id: String,
        countdown_secs: u8,
    },
    RoomCreated {
        room_id: String,
        invite_code: String,
    },
    PlayerJoined {
        player_id: String,
        username: String,
    },
    PlayerLeft {
        player_id: String,
    },
    PlayerReconnect {
        player_id: String,
    },
    ChatMessage {
        player_id: String,
        username: String,
        content: String,
    },
    Pong {
        client_time: u64,
        server_time: u64,
    },
    Error {
        code: u16,
        message: String,
    },
    MatchOver {
        winner: RoundWinner,
    },
    GameOver {
        winner_team: Option<u8>,
    },
}

const KNOWN_SERVER_TYPES: &[&str] = &[
    "room_state",
    "snapshot",
    "match_found",
    "room_created",
    "player_joined",
    "player_left",
    "player_reconnect",
    "chat_message",
    "pong",
    "error",
    "match_over",
    "game_over",
];

/// Decode one server message. `Ok(None)` means an unknown `type`, which the
/// client ignores for forward compatibility.
pub fn decode_server(text: &str) -> Result<Option<ServerMsg>, serde_json::Error> {
    let value: serde_json::Value = serde_json::from_str(text)?;
    let kind = value
        .get("type")
        .and_then(|kind| kind.as_str())
        .unwrap_or("");
    if !KNOWN_SERVER_TYPES.contains(&kind) {
        return Ok(None);
    }
    serde_json::from_value(value).map(Some)
}

// ---------------------------------------------------------------
// Payloads
// ---------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct RoomState {
    pub room_id: String,
    pub mode: String,
    pub map: MapInfo,
    #[serde(default)]
    pub players: Vec<PlayerInfo>,
    pub tuning: TuningInfo,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MapInfo {
    pub id: u8,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlayerInfo {
    pub id: String,
    pub username: String,
    pub color_slot: u8,
    #[serde(default)]
    pub team: Option<u8>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TuningInfo {
    pub tick_rate_hz: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Snapshot {
    pub tick: u64,
    pub phase: Phase,
    #[serde(default)]
    pub round: u32,
    #[serde(default)]
    pub tanks: Vec<Tank>,
    #[serde(default)]
    pub scores: Scores,
    #[serde(default)]
    pub events: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Scores {
    #[serde(default)]
    pub round_wins: Vec<u32>,
    #[serde(default)]
    pub captures: Vec<u32>,
    #[serde(default)]
    pub ctf_ticks: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Tank {
    pub id: String,
    pub color_slot: u8,
    #[serde(default)]
    pub team: Option<u8>,
    pub position: Vec2,
    #[serde(default)]
    pub rotation_deg: f32,
    #[serde(default)]
    pub velocity: Vec2,
    #[serde(default)]
    pub alive: bool,
    #[serde(default)]
    pub disconnected: bool,
    #[serde(default)]
    pub bot: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Default)]
pub struct Vec2 {
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Waiting,
    Countdown {
        ticks_remaining: u32,
    },
    InProgress,
    RoundOver {
        winner: RoundWinner,
        ticks_remaining: u32,
    },
    MatchOver {
        winner: RoundWinner,
    },
}

impl Phase {
    /// Short label for the debug overlay.
    pub fn label(&self) -> String {
        match self {
            Phase::Waiting => "waiting".to_string(),
            Phase::Countdown { ticks_remaining } => format!("countdown({ticks_remaining})"),
            Phase::InProgress => "in_progress".to_string(),
            Phase::RoundOver {
                winner,
                ticks_remaining,
            } => format!("round_over({winner:?}, {ticks_remaining})"),
            Phase::MatchOver { winner } => format!("match_over({winner:?})"),
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RoundWinner {
    Player(u8),
    Team(u8),
    Draw,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_envelope_has_version_and_type() {
        let json = ClientMsg::Input {
            button: true,
            press_seq: 3,
        }
        .to_json();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["v"], 2);
        assert_eq!(value["type"], "input");
        assert_eq!(value["press_seq"], 3);
    }

    #[test]
    fn phase_shapes_match_the_doc() {
        let phase: Phase = serde_json::from_str(r#""in_progress""#).unwrap();
        assert_eq!(phase, Phase::InProgress);

        let phase: Phase = serde_json::from_str(r#"{"countdown":{"ticks_remaining":90}}"#).unwrap();
        assert_eq!(
            phase,
            Phase::Countdown {
                ticks_remaining: 90
            }
        );

        let phase: Phase =
            serde_json::from_str(r#"{"round_over":{"winner":{"player":2},"ticks_remaining":90}}"#)
                .unwrap();
        assert_eq!(
            phase,
            Phase::RoundOver {
                winner: RoundWinner::Player(2),
                ticks_remaining: 90
            }
        );

        let winner: RoundWinner = serde_json::from_str(r#""draw""#).unwrap();
        assert_eq!(winner, RoundWinner::Draw);
    }

    #[test]
    fn unknown_server_types_are_ignored() {
        assert!(
            decode_server(r#"{"type":"future_thing","x":1}"#)
                .unwrap()
                .is_none()
        );
        assert!(
            decode_server(r#"{"type":"pong","client_time":1,"server_time":2}"#)
                .unwrap()
                .is_some()
        );
    }
}
