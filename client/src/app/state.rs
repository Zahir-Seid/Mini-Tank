//! Everything the client remembers between frames. Mutated only by `reduce`.

use uuid::Uuid;

use crate::game::view::MatchView;
use crate::input::ButtonState;
use crate::net::client::ReqId;
use crate::net::conn::ConnState;

use super::screen::{ReconnectTarget, Screen};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub token: String,
    /// Rotating refresh token. `None` for legacy sessions saved before
    /// refresh existed: those simply log out when the access token expires.
    pub refresh_token: Option<String>,
    pub player_id: Uuid,
    pub username: String,
}

impl Session {
    /// JSON blob written to storage. The access token is kept so a restart
    /// does not need a refresh round-trip; the refresh token survives expiry.
    pub fn to_storage(&self) -> String {
        serde_json::json!({
            "access_token": &self.token,
            "refresh_token": &self.refresh_token,
            "player_id": self.player_id.to_string(),
            "username": &self.username,
        })
        .to_string()
    }

    /// Parse a stored session. A bare JWT (the old format) is accepted as an
    /// access token without a refresh token.
    pub fn from_storage(raw: &str) -> Option<Self> {
        if !raw.trim_start().starts_with('{') {
            return Some(Self {
                token: raw.to_string(),
                ..Self::default()
            });
        }
        let value: serde_json::Value = serde_json::from_str(raw).ok()?;
        let token = value.get("access_token")?.as_str()?.to_string();
        if token.is_empty() {
            return None;
        }
        let refresh_token = value
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let player_id = value
            .get("player_id")
            .and_then(|v| v.as_str())
            .and_then(|text| Uuid::parse_str(text).ok())
            .unwrap_or_default();
        let username = value
            .get("username")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        Some(Self {
            token,
            refresh_token,
            player_id,
            username,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoginForm {
    pub username: String,
    pub password: String,
    /// true = register, false = login.
    pub register: bool,
    pub error: Option<String>,
}

/// Persisted user settings (JSON in Ply storage).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub master_volume: f32,
    pub effects_volume: f32,
    pub music_volume: f32,
    pub screen_shake: bool,
    pub debug_overlay: bool,
    /// Debug name of the bound key, e.g. "Space".
    pub button_key: String,
    /// Transient: waiting for the next key press.
    pub rebinding: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            master_volume: 0.8,
            effects_volume: 0.8,
            music_volume: 0.5,
            screen_shake: true,
            debug_overlay: false,
            button_key: "Space".to_string(),
            rebinding: false,
        }
    }
}

impl Settings {
    pub const VOLUME_STEPS: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

    pub fn cycle(volume: f32) -> f32 {
        let index = Self::VOLUME_STEPS
            .iter()
            .position(|step| (*step - volume).abs() < 1e-3)
            .unwrap_or(0);
        Self::VOLUME_STEPS[(index + 1) % Self::VOLUME_STEPS.len()]
    }

    pub fn to_json(&self) -> String {
        serde_json::json!({
            "master_volume": self.master_volume,
            "effects_volume": self.effects_volume,
            "music_volume": self.music_volume,
            "screen_shake": self.screen_shake,
            "debug_overlay": self.debug_overlay,
            "button_key": self.button_key,
        })
        .to_string()
    }

    pub fn from_json(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut settings = Settings::default();
        if let Some(volume) = value.get("master_volume").and_then(|v| v.as_f64()) {
            settings.master_volume = volume as f32;
        }
        if let Some(volume) = value.get("effects_volume").and_then(|v| v.as_f64()) {
            settings.effects_volume = volume as f32;
        }
        if let Some(volume) = value.get("music_volume").and_then(|v| v.as_f64()) {
            settings.music_volume = volume as f32;
        }
        if let Some(flag) = value.get("screen_shake").and_then(|v| v.as_bool()) {
            settings.screen_shake = flag;
        }
        if let Some(flag) = value.get("debug_overlay").and_then(|v| v.as_bool()) {
            settings.debug_overlay = flag;
        }
        if let Some(key) = value.get("button_key").and_then(|v| v.as_str()) {
            settings.button_key = key.to_string();
        }
        Some(settings)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeChannel {
    Master,
    Effects,
    Music,
}

#[derive(Debug, Clone, Default)]
pub struct PrivateRoom {
    /// This client created the room (may start it).
    pub is_host: bool,
    pub invite_code: Option<String>,
    pub join_code: String,
    pub mode: String,
    pub map_id: u8,
}

#[derive(Debug, Clone)]
pub struct ChatLine {
    pub username: String,
    pub content: String,
}

/// Top-level game family shown in the Play flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeFamily {
    Deathmatch,
    Ctf,
}

impl ModeFamily {
    pub fn label(self) -> &'static str {
        match self {
            ModeFamily::Deathmatch => "DEATHMATCH",
            ModeFamily::Ctf => "CAPTURE THE FLAG",
        }
    }

    /// `(server mode, menu label)`. Deathmatch is free-for-all by player
    /// count; CTF is team-based, so it has no 1v1.
    pub fn modes(self) -> &'static [(&'static str, &'static str)] {
        match self {
            ModeFamily::Deathmatch => &[
                ("classic_2", "1v1"),
                ("classic_3", "3-player FFA"),
                ("classic_4", "4-player FFA"),
            ],
            ModeFamily::Ctf => &[("ctf_2v2", "2v2"), ("ctf_3v3", "3v3")],
        }
    }
}

/// Human label for a server mode key.
pub fn mode_label(mode: &str) -> &str {
    match mode {
        "classic_2" => "Deathmatch 1v1",
        "classic_3" => "Deathmatch 3-player",
        "classic_4" => "Deathmatch 4-player",
        "ctf_2v2" => "Capture the Flag 2v2",
        "ctf_3v3" => "Capture the Flag 3v3",
        other => other,
    }
}

/// A map can be played in `mode` only when its family matches. This mirrors
/// the server's validation so the client never sends a pair it knows is bad.
pub fn map_valid_for(mode: &str, map_id: u8) -> bool {
    let ctf = mode.starts_with("ctf");
    minitank_core::sim::map::GameMap::by_id(map_id).is_some_and(|map| map.ctf == ctf)
}

/// Menu state for the two-step Play flow.
#[derive(Debug, Clone, Default)]
pub struct PlayState {
    /// None = still choosing the game type.
    pub family: Option<ModeFamily>,
    /// Play the chosen mode against bots instead of matchmaking.
    pub practice: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ChatState {
    pub open: bool,
    pub input: String,
    pub lines: Vec<ChatLine>,
}

impl ChatState {
    pub fn push(&mut self, username: String, content: String) {
        self.lines.push(ChatLine { username, content });
        if self.lines.len() > 50 {
            self.lines.remove(0);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LobbyState {
    pub mode: Option<String>,
    pub room_id: Option<Uuid>,
    pub queued: bool,
    /// Send the queue join as soon as the socket is open.
    pub pending_join: bool,
    /// The next room_state is a practice room: start it with bots.
    pub practice: bool,
    /// The current match was started from Practice (local bot play).
    pub practice_match: bool,
    /// Room is a private lobby (not a running match).
    pub in_private_lobby: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PingState {
    /// Smoothed round-trip time in milliseconds.
    pub ewma_ms: Option<f64>,
    /// (client_time sent, local seconds when sent).
    pub sent: Option<(u64, f64)>,
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub snapshots: u32,
    pub window_started: f64,
    pub rate: f64,
    pub last_bytes: usize,
}

/// The HTTP request currently in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingRequest {
    Auth {
        register: bool,
    },
    Ticket,
    /// Exchanging the refresh token for a new access token.
    Refresh,
}

pub struct AppState {
    pub screen: Screen,
    pub session: Option<Session>,
    pub conn: ConnState,
    pub login: LoginForm,
    pub lobby: LobbyState,
    pub play: PlayState,
    pub match_view: Option<MatchView>,
    pub toasts: Vec<String>,
    pub pending: Option<(ReqId, PendingRequest)>,
    /// Monotonic seconds, injected by `Action::Tick`.
    pub now: f64,
    /// Monotonic for the whole app session; never reset by reconnect/rematch.
    pub press_seq: u32,
    /// A refresh was already tried for this expiry: a second 401 logs out
    /// instead of looping.
    pub refresh_attempted: bool,
    pub last_sent_button: bool,
    pub input_tick: u32,
    pub last_ping_at: f64,
    pub ping: PingState,
    pub stats: Stats,
    pub storage_available: bool,
    /// If the socket reopens but no room_state arrives by then, the room is gone.
    pub reconnect_deadline: Option<f64>,
    pub debug_overlay: bool,
    pub last_button: ButtonState,
    /// Esc menu is open.
    pub paused: bool,
    pub private: PrivateRoom,
    pub chat: ChatState,
    pub settings: Settings,
    /// Sounds requested by the reducer, drained by the frame loop.
    pub pending_sounds: Vec<crate::audio::Sound>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            screen: Screen::Boot,
            session: None,
            conn: ConnState::Disconnected,
            login: LoginForm::default(),
            lobby: LobbyState::default(),
            play: PlayState::default(),
            match_view: None,
            toasts: Vec::new(),
            pending: None,
            now: 0.0,
            press_seq: 0,
            refresh_attempted: false,
            last_sent_button: false,
            input_tick: 0,
            last_ping_at: 0.0,
            ping: PingState::default(),
            stats: Stats::default(),
            storage_available: false,
            reconnect_deadline: None,
            debug_overlay: false,
            last_button: ButtonState::default(),
            paused: false,
            private: PrivateRoom {
                mode: "classic_2".to_string(),
                map_id: 1,
                ..Default::default()
            },
            chat: ChatState::default(),
            settings: Settings::default(),
            pending_sounds: Vec::new(),
        }
    }
}

impl AppState {
    pub fn toast(&mut self, message: impl Into<String>) {
        let message = message.into();
        // Keep only the newest few toasts.
        self.toasts.push(message);
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn reconnect_target(&self) -> Option<ReconnectTarget> {
        match &self.screen {
            Screen::Reconnecting { return_to } => Some(*return_to),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_storage_round_trips_and_reads_legacy_tokens() {
        let session = Session {
            token: "jwt".to_string(),
            refresh_token: Some("refresh".to_string()),
            player_id: Uuid::from_u128(7),
            username: "alice".to_string(),
        };
        let restored = Session::from_storage(&session.to_storage()).expect("round trip");
        assert_eq!(restored, session);

        // Sessions saved before refresh existed are a bare JWT.
        let legacy = Session::from_storage("old-jwt").expect("legacy token");
        assert_eq!(legacy.token, "old-jwt");
        assert!(legacy.refresh_token.is_none());

        assert!(Session::from_storage(r#"{"refresh_token":"x"}"#).is_none());
    }
}
